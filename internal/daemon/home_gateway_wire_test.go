package daemon_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/google/uuid"
	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

type testPhone struct {
	t                *testing.T
	phone            *testworld.Phone
	qr               testworld.PhoneQR
	socket           *testworld.PhoneSocket
	fromHome         chan []byte
	couriers         chan protocol.CourierFrame
	chatPages        chan protocol.ChatRowsFrame
	fileChunks       chan protocol.FileChunkFrame
	homeOnline       atomic.Bool
	presence         chan struct{}
	closed           chan struct{}
	ended            error
	left             chan struct{}
	asks             map[string]homegateway.HomeGatewayAsk
	askIDs           []string
	seeds            map[string]homegateway.HomeGatewaySeed
	seedIDs          []string
	heldStartResults [][]byte
}

// connectPhone pairs a phone named name with profileID through the world's Cloud Relay stand-in, as the phone app does
// once it scans the desktop's QR code, and leaves it to say hello.
func connectPhone(t *testing.T, w *world, name, profileID string) *testPhone {
	t.Helper()
	app := w.TrustedApp(profileID)
	testworld.Request(app, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	begun := beginPhonePairing(app, profileID)
	if !begun.Success {
		t.Fatalf("phone_pair_begin for %s: %s", profileID, protocol.Deref(begun.Error))
	}
	qr := testworld.ParsePhoneQR(t, begun.PairingCode.Qr)
	paired := testworld.NewPhone(t, w.cloud, name)
	socket, err := paired.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	return listeningPhone(t, paired, qr, socket)
}

// back is the phone connecting again after its link ended, welcomed.
func (p *testPhone) back() *testPhone {
	p.t.Helper()
	again := p.dialsAgain()
	again.welcomed()
	return again
}

// dialsAgain is the phone connecting again before it says hello. The home answers it only after it read everything
// that the Cloud Relay sent it before, the end of the phone's last link included.
func (p *testPhone) dialsAgain() *testPhone {
	p.t.Helper()
	socket, err := p.phone.Dial(p.qr)
	if err != nil {
		p.t.Fatal(err)
	}
	if err := socket.Resume(p.qr); err != nil {
		p.t.Fatal(err)
	}
	return listeningPhone(p.t, p.phone, p.qr, socket)
}

func listeningPhone(t *testing.T, phone *testworld.Phone, qr testworld.PhoneQR, socket *testworld.PhoneSocket) *testPhone {
	p := &testPhone{t: t, phone: phone, qr: qr, socket: socket, fromHome: make(chan []byte, 64), couriers: make(chan protocol.CourierFrame, 64), chatPages: make(chan protocol.ChatRowsFrame, 64), fileChunks: make(chan protocol.FileChunkFrame, 64), presence: make(chan struct{}, 1), closed: make(chan struct{}), left: make(chan struct{}), asks: map[string]homegateway.HomeGatewayAsk{}, seeds: map[string]homegateway.HomeGatewaySeed{}}
	p.homeOnline.Store(true)
	go p.listen()
	t.Cleanup(func() {
		p.leave()
		<-p.closed
	})
	return p
}

func beginPhonePairing(app *testworld.Peer, profileID string) protocol.PhonePairBeginResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: requestID, ProfileID: protocol.ProfileID(profileID)},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == requestID })
}

func (p *testPhone) listen() {
	defer close(p.closed)
	for {
		delivered, err := p.socket.Receive()
		if err != nil {
			p.ended = err
			return
		}
		if delivered.HomeOnline != nil {
			p.homeOnline.Store(*delivered.HomeOnline)
			select {
			case p.presence <- struct{}{}:
			default:
			}
			continue
		}
		if !p.keep(delivered.Message) {
			return
		}
	}
}

func (p *testPhone) keep(message []byte) bool {
	switch message[0] {
	case protocol.BinaryFrameTypeCourier:
		frame, err := protocol.DecodeCourierFrame(message)
		return err == nil && offer(p.couriers, frame, p.left)
	case protocol.BinaryFrameTypeChatRows:
		frame, err := protocol.DecodeChatRowsFrame(message)
		return err == nil && offer(p.chatPages, frame, p.left)
	case protocol.BinaryFrameTypeFileChunk:
		frame, err := protocol.DecodeFileChunkFrame(message)
		return err == nil && offer(p.fileChunks, frame, p.left)
	}
	return offer(p.fromHome, message, p.left)
}

func offer[T any](to chan<- T, message T, left <-chan struct{}) bool {
	select {
	case to <- message:
		return true
	case <-left:
		return false
	}
}

// leave closes the phone's socket, as a phone app does when it goes away.
func (p *testPhone) leave() {
	select {
	case <-p.left:
	default:
		close(p.left)
		p.socket.Close()
	}
}

func (p *testPhone) hello(api int) {
	p.t.Helper()
	p.send(homegateway.HomeGatewayHello{Cmd: "hello", API: api, DeviceID: "phone"})
}

func (p *testPhone) send(message any) {
	p.t.Helper()
	select {
	case <-p.closed:
		frame, _ := json.Marshal(message)
		p.t.Fatalf("the home closed the link before %s", frame)
	default:
	}
	p.socket.Send(message)
}

// next skips events until one of kind event arrives, keeping the asks it passes as a phone does.
func (p *testPhone) next(event string, out any) {
	p.t.Helper()
	if event == "crew_start_result" && len(p.heldStartResults) > 0 {
		frame := p.heldStartResults[0]
		p.heldStartResults = p.heldStartResults[1:]
		if err := json.Unmarshal(frame, out); err != nil {
			p.t.Fatalf("decode %s: %v", frame, err)
		}
		return
	}
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		frame := p.receive(guard, event)
		var head struct {
			Event string `json:"event"`
		}
		_ = json.Unmarshal(frame, &head)
		if head.Event != event {
			if head.Event == "crew_start_result" {
				p.heldStartResults = append(p.heldStartResults, frame)
			}
			continue
		}
		if err := json.Unmarshal(frame, out); err != nil {
			p.t.Fatalf("decode %s: %v", frame, err)
		}
		return
	}
}

func (p *testPhone) receive(guard *time.Timer, awaiting string) []byte {
	p.t.Helper()
	select {
	case frame := <-p.fromHome:
		var head struct {
			Event string `json:"event"`
		}
		if err := json.Unmarshal(frame, &head); err != nil {
			p.t.Fatalf("the home sent %s, which is not a Home Gateway event", frame)
		}
		switch head.Event {
		case "ask":
			var message homegateway.HomeGatewayAskEvent
			if err := json.Unmarshal(frame, &message); err != nil {
				p.t.Fatalf("decode %s: %v", frame, err)
			}
			p.asks[message.Ask.ID] = message.Ask
		case "asks":
			var message homegateway.HomeGatewayAsks
			if err := json.Unmarshal(frame, &message); err != nil {
				p.t.Fatalf("decode %s: %v", frame, err)
			}
			p.askIDs = message.Ids
		case "garden_seeds":
			var message homegateway.HomeGatewayGardenSeeds
			if err := json.Unmarshal(frame, &message); err != nil {
				p.t.Fatalf("decode %s: %v", frame, err)
			}
			for _, seed := range message.Seeds {
				p.seeds[seed.ID] = seed
			}
		case "garden":
			var message homegateway.HomeGatewayGarden
			if err := json.Unmarshal(frame, &message); err != nil {
				p.t.Fatalf("decode %s: %v", frame, err)
			}
			p.seedIDs = message.Ids
		}
		return frame
	case <-guard.C:
		p.t.Fatalf("still awaiting %s after fakeagent.HangGuard=%s; the phone shows asks %v", awaiting, fakeagent.HangGuard, p.askIDs)
		return nil
	}
}

func (p *testPhone) sessions() []homegateway.HomeGatewaySession {
	p.t.Helper()
	var message homegateway.HomeGatewaySessions
	p.next("sessions", &message)
	return message.Sessions
}

func (p *testPhone) refusedWith(message string) {
	p.t.Helper()
	var refused homegateway.HomeGatewayRefused
	p.next("refused", &refused)
	if refused.Message != message {
		p.t.Fatalf("refused with %q, want %q", refused.Message, message)
	}
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	select {
	case <-p.closed:
	case <-guard.C:
		p.t.Fatalf("the home kept the link open after refusing it")
	}
}

// awaitUnserved waits until the Cloud Relay shows the phone its home offline, or the home closes the phone's link.
func (p *testPhone) awaitUnserved() {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for p.homeOnline.Load() {
		select {
		case <-p.presence:
		case <-p.closed:
			return
		case <-guard.C:
			p.t.Fatalf("the home still served the phone after fakeagent.HangGuard=%s", fakeagent.HangGuard)
		}
	}
}

// awaitClosedBy waits until the phone's link closes with code: 4000 when the home closed it, 4403 when the Cloud
// Relay's allowlist no longer admits the phone.
func (p *testPhone) awaitClosedBy(code websocket.StatusCode) {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	select {
	case <-p.closed:
	case <-guard.C:
		p.t.Fatalf("the phone's link stayed open for fakeagent.HangGuard=%s", fakeagent.HangGuard)
	}
	if got := websocket.CloseStatus(p.ended); got != code {
		p.t.Fatalf("the phone's link closed with %v (%v), want %d", got, p.ended, code)
	}
}

func homeGatewaySessionIDs(sessions []homegateway.HomeGatewaySession) []string {
	ids := []string{}
	for _, session := range sessions {
		ids = append(ids, session.ID)
	}
	return ids
}

const phoneAccessOff = "Phone access is off. Turn it on in Settings → Experimental → Phone access (phone_access_enabled)"

func TestHomeGatewayServesOnlyThePairedProfilesSessionsAndKeepsThemCurrent(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"theirs", string(work.ID)}} {
		if err := w.InjectSession(s.id, s.id+" label", w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}

	phone := connectPhone(t, w, "phone-a", personal)
	phone.hello(99)
	var welcome homegateway.HomeGatewayWelcome
	phone.next("welcome", &welcome)
	if welcome.API != homegateway.APIVersion || welcome.Profile.ID != personal || welcome.HomeName == "" {
		t.Fatalf("welcome = %+v, want api %d for profile %s from a named home", welcome, homegateway.APIVersion, personal)
	}
	initial := phone.sessions()
	if len(initial) != 1 || initial[0].ID != "mine" || initial[0].Title != "mine label" || initial[0].State != homegateway.HomeGatewaySessionStateLaunching || initial[0].Offline {
		t.Fatalf("sessions = %+v, want only the launching session mine", initial)
	}

	if err := cli.UpdateState(protocol.TerminalID(w.Terminal("theirs")), protocol.StateWorking); err != nil {
		t.Fatal(err)
	}
	if err := cli.UpdateState(protocol.TerminalID(w.Terminal("mine")), protocol.StatePendingApproval); err != nil {
		t.Fatal(err)
	}
	waiting := phone.sessions()
	if len(waiting) != 1 || waiting[0].State != homegateway.HomeGatewaySessionStateNeedsApproval || waiting[0].WaitingSince == nil {
		t.Fatalf("sessions after mine asked for approval = %+v, want mine alone, needs_approval, with waiting_since", waiting)
	}

	if err := w.InjectSession("theirs-too", "theirs too", w.Path("theirs-too"), "claude", string(work.ID)); err != nil {
		t.Fatal(err)
	}
	if err := w.InjectSession("mine-too", "mine too", w.Path("mine-too"), "codex", personal); err != nil {
		t.Fatal(err)
	}
	if ids := homeGatewaySessionIDs(phone.sessions()); len(ids) != 2 || ids[0] != "mine" || ids[1] != "mine-too" {
		t.Fatalf("sessions after both profiles gained one = %v, want mine and mine-too", ids)
	}

	other := connectPhone(t, w, "phone-b", string(work.ID))
	other.hello(homegateway.APIVersion)
	other.next("welcome", &welcome)
	if welcome.API != homegateway.APIVersion || welcome.Profile.ID != string(work.ID) || welcome.Profile.Name != "Work" {
		t.Fatalf("welcome for the work pairing = %+v", welcome)
	}
	if ids := homeGatewaySessionIDs(other.sessions()); len(ids) != 2 || ids[0] != "theirs" || ids[1] != "theirs-too" {
		t.Fatalf("the work pairing sees %v, want theirs and theirs-too", ids)
	}
}

func TestHomeGatewayTellsAnAPI17PhoneWhichSessionsOweATurnInAnyState(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	session, _, owed := owingIdleAgent(t, w, app, cli)
	if owed.State != protocol.SessionStateIdle {
		t.Fatalf("the agent is %s, want idle", owed.State)
	}
	for _, api := range []int{16, 17} {
		phone := connectPhone(t, w, fmt.Sprintf("phone-api%d", api), app.SelectedProfile())
		phone.hello(api)
		var welcome homegateway.HomeGatewayWelcome
		phone.next("welcome", &welcome)
		sessions := phone.sessions()
		if len(sessions) != 1 || sessions[0].ID != session || sessions[0].State != homegateway.HomeGatewaySessionStateIdle {
			t.Fatalf("api %d sessions = %+v, want the idle session %s", api, sessions, session)
		}
		if got, want := protocol.Deref(sessions[0].TurnOwed), api >= 17; got != want {
			t.Fatalf("api %d phone sees turn_owed=%t, want %t", api, got, want)
		}
	}
}

func TestHomeGatewayRefusesPhonesItCannotServe(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	profile := app.SelectedProfile()
	setSetting(t, app, "phone_access_enabled", "true")
	served := connectPhone(t, w, "phone", profile)
	served.welcomed()
	served.sessions()

	setSetting(t, app, "phone_access_enabled", "false")
	served.awaitUnserved()
	if refused := beginPhonePairing(app, profile); refused.Success || protocol.Deref(refused.Error) != phoneAccessOff {
		t.Fatalf("phone_pair_begin with phone access off = %+v (error %q), want refused with %q", refused, protocol.Deref(refused.Error), phoneAccessOff)
	}

	setSetting(t, app, "phone_access_enabled", "true")
	tooOld := connectPhone(t, w, "phone", profile)
	tooOld.hello(0)
	tooOld.refusedWith(fmt.Sprintf("this phone speaks api 0 and this home serves api %d to %d; update the attn phone app", homegateway.OldestAPIVersion, homegateway.APIVersion))

	side := createProfile(app, "Side")
	gone := connectPhone(t, w, "side-phone", string(side.ID))
	gone.welcomed()
	release := w.cloud.HoldAllowlists()
	deleted := uuid.NewString()
	mustProfileRequest(app, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: deleted, ProfileID: side.ID, ExpectedRevision: side.Revision}, deleted)
	gone.awaitClosedBy(4000)
	release()
}

func TestHomeGatewayAnswersACommandItCannotReadOrDoesNotServeAndKeepsThePhoneConnected(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()

	for _, unread := range []struct{ frame, event, field string }{
		{`{"cmd":"artifact_get","request_id":"r-artifact","artifact_id":"art-1","offset":"start"}`, "artifact_error", "offset"},
		{`{"cmd":"ask_answer","request_id":"r-answer","ask_id":42,"answers":[]}`, "ask_answer_result", "ask_id"},
		{`{"cmd":"ask_image","request_id":"r-image","ask_id":"a-1","src":"shot.png","offset":"start"}`, "ask_image_error", "offset"},
		{`{"cmd":"ask_seed_mentions","request_id":"r-mentions","ask_id":7}`, "ask_seed_mentions_result", "ask_id"},
		{`{"cmd":"crew_start","request_id":"r-crew","crew_member":["keel"]}`, "crew_start_result", "crew_member"},
		{`{"cmd":"seed_body_get","request_id":"r-body","seed_id":"s-1","offset":"start"}`, "seed_error", "offset"},
		{`{"cmd":"seed_get","request_id":"r-get","seed_id":true}`, "seed_error", "seed_id"},
		{`{"cmd":"seed_lookup","request_id":"r-lookup","ids":"s-1"}`, "seed_lookup_result", "ids"},
		{`{"cmd":"garden_search","request_id":"r-search","first":"all"}`, "garden_search_result", "first"},
		{`{"cmd":"sessions_closed","request_id":"r-closed","ids":"s-1"}`, "sessions_closed_result", "ids"},
		{`{"cmd":"seed_note","request_id":"r-note","seed_id":"s-1","body":{}}`, "seed_result", "body"},
		{`{"cmd":"seed_move","request_id":"r-move","seed_id":"s-1","verb":"park","text":1}`, "seed_result", "text"},
		{`{"cmd":"seed_wait_end","request_id":"r-wait","seed_id":"s-1","action":2}`, "seed_result", "action"},
		{`{"cmd":"approval_rule_revoke","request_id":"r-revoke","id":7}`, "chat_result", "id"},
		{`{"cmd":"chat_continue","request_id":"r-continue","session_id":7}`, "chat_result", "session_id"},
		{`{"cmd":"chat_rows","request_id":"r-rows","session_id":"s-1","from":"start"}`, "chat_rows_result", "from"},
		{`{"cmd":"chat_stop","request_id":"r-stop","session_id":"s-1","target":"what runs"}`, "chat_result", "target"},
		{`{"cmd":"submit_prompt","request_id":"r-submit","session_id":"s-1","text":5}`, "submit_result", "text"},
	} {
		var sent struct {
			Cmd       string `json:"cmd"`
			RequestID string `json:"request_id"`
		}
		_ = json.Unmarshal([]byte(unread.frame), &sent)
		var answer struct {
			Event   string `json:"event"`
			Error   string `json:"error"`
			Message string `json:"message"`
		}
		if err := json.Unmarshal(phone.request(json.RawMessage(unread.frame), sent.RequestID), &answer); err != nil {
			t.Fatal(err)
		}
		reason := answer.Error + answer.Message
		if answer.Event != unread.event || !strings.Contains(reason, sent.Cmd) || !strings.Contains(reason, unread.field) {
			t.Errorf("%s got %+v, want %s naming %s and its field %s", unread.frame, answer, unread.event, sent.Cmd, unread.field)
		}
	}

	phone.send(json.RawMessage(`{"cmd":"terminal_attach","terminal_id":"t-1","cols":"wide","rows":24,"credit":4096}`))
	var failed homegateway.TerminalError
	phone.next("terminal_error", &failed)
	if failed.TerminalID != "t-1" || !strings.Contains(failed.Message, "terminal_attach") || !strings.Contains(failed.Message, "cols") {
		t.Errorf("a terminal_attach with words for cols got %+v, want terminal_error for t-1 naming cols", failed)
	}

	phone.send(json.RawMessage(`{"cmd":"chat_watch","session_id":"s-1","courier":"c-1","resume":"where I was"}`))
	if reason := phone.courierEnded("c-1").Reason; !strings.Contains(reason, "chat_watch") || !strings.Contains(reason, "resume") {
		t.Errorf("a chat_watch with words for resume ended with %q, want it naming resume", reason)
	}

	var unserved homegateway.HomeGatewayUnserved
	if err := json.Unmarshal(phone.request(json.RawMessage(`{"cmd":"plant_seed_from_the_future","request_id":"r-future"}`), "r-future"), &unserved); err != nil {
		t.Fatal(err)
	}
	if unserved.Event != "unserved" || unserved.Cmd != "plant_seed_from_the_future" {
		t.Errorf("a command this home does not serve got %+v, want unserved naming it", unserved)
	}

	phone.send(homegateway.HomeGatewayPing{Cmd: "ping"})
	var pong homegateway.HomeGatewayPong
	phone.next("pong", &pong)
}

// showsAsks waits until the asks the phone shows match, and returns them.
func (p *testPhone) showsAsks(match func([]homegateway.HomeGatewayAsk) bool) []homegateway.HomeGatewayAsk {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		if p.askIDs != nil {
			asks := []homegateway.HomeGatewayAsk{}
			for _, id := range p.askIDs {
				asks = append(asks, p.asks[id])
			}
			if match(asks) {
				return asks
			}
		}
		p.receive(guard, "matching asks")
	}
}

func (p *testPhone) askList() []homegateway.HomeGatewayAsk {
	p.t.Helper()
	return p.showsAsks(func([]homegateway.HomeGatewayAsk) bool { return true })
}

func (p *testPhone) welcomed() {
	p.t.Helper()
	p.hello(homegateway.APIVersion)
	var welcome homegateway.HomeGatewayWelcome
	p.next("welcome", &welcome)
}

func (p *testPhone) answer(askID string, answers []homegateway.HomeGatewayAskAnswer, note string) homegateway.HomeGatewayAskAnswerResult {
	p.t.Helper()
	return p.sendAnswer(homegateway.HomeGatewayAskAnswerCommand{AskID: askID, Answers: answers, Note: &note})
}

func (p *testPhone) answerSeeing(askID string, answers []homegateway.HomeGatewayAskAnswer, seen []homegateway.HomeGatewayAskAnswerArtifact) homegateway.HomeGatewayAskAnswerResult {
	p.t.Helper()
	return p.sendAnswer(homegateway.HomeGatewayAskAnswerCommand{AskID: askID, Answers: answers, ArtifactsSeen: seen})
}

func (p *testPhone) answerToChief(askID string, answers []homegateway.HomeGatewayAskAnswer) homegateway.HomeGatewayAskAnswerResult {
	p.t.Helper()
	return p.sendAnswer(homegateway.HomeGatewayAskAnswerCommand{AskID: askID, Answers: answers, ToChief: protocol.Ptr(true)})
}

func (p *testPhone) dismiss(askID string) homegateway.HomeGatewayAskDismissResult {
	p.t.Helper()
	requestID := uuid.NewString()
	p.send(homegateway.HomeGatewayAskDismissCommand{Cmd: "ask_dismiss", RequestID: requestID, AskID: askID})
	var result homegateway.HomeGatewayAskDismissResult
	p.next("ask_dismiss_result", &result)
	if result.RequestID != requestID {
		p.t.Fatalf("dismiss result %+v, want request %s", result, requestID)
	}
	return result
}

func (p *testPhone) sendAnswer(command homegateway.HomeGatewayAskAnswerCommand) homegateway.HomeGatewayAskAnswerResult {
	p.t.Helper()
	requestID := uuid.NewString()
	command.Cmd, command.RequestID = "ask_answer", requestID
	p.send(command)
	var result homegateway.HomeGatewayAskAnswerResult
	p.next("ask_answer_result", &result)
	if result.RequestID != requestID {
		p.t.Fatalf("answer result %+v, want request %s", result, requestID)
	}
	return result
}

func TestHomeGatewayShowsThePairedProfilesAsksAndAnswersThemAsTheDesktopDoes(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	home := app.SelectedProfile()
	side := createProfile(app, "Side")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(asker)
	sideAsker := w.Spawn(w.AppOn(string(side.ID)), fakeagent.Claude, w.Path("side"))
	w.Launched(sideAsker)
	sideAsk, err := cli.AskOpen(protocol.SessionID(sideAsker), "", cacheAsk, "", w.Path("side"))
	if err != nil {
		t.Fatalf("side ask: %v", err)
	}

	phone := connectPhone(t, w, "phone", home)
	phone.welcomed()
	if asks := phone.askList(); len(asks) != 0 {
		t.Fatalf("the phone starts with %+v, want no asks: the only one belongs to another profile", asks)
	}

	asked, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	asks := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 })
	if asks[0].ID != asked.ID || asks[0].SessionID != asker || asks[0].Subject != "Which store should keep the cache?" || asks[0].Reply != nil {
		t.Fatalf("the phone shows %+v, want the open ask %s from %s", asks, asked.ID, asker)
	}
	parts := asks[0].Parts
	if len(parts) != 2 || parts[0].Markdown == nil || parts[1].Question == nil {
		t.Fatalf("the ask reads %+v, want the prose then the question", parts)
	}
	question := parts[1].Question
	if question.Kind != homegateway.HomeGatewayAskQuestionKindOne || len(question.Choices) != 2 || protocol.Deref(question.Recommended) != "Postgres" || question.Choices[0].Description == nil {
		t.Fatalf("the question reads %+v, want one of two described choices with Postgres recommended", question)
	}
	if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Redis already runs in staging.", w.Path("shop")); err != nil {
		t.Fatalf("amend: %v", err)
	}
	amended := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 && len(asks[0].Parts) == 3 })
	if part := amended[0].Parts[2]; protocol.Deref(part.Markdown) != "Redis already runs in staging." || part.AmendedAt == nil || part.Question != nil {
		t.Fatalf("the phone shows the last part %+v, want the amendment with its time", part)
	}
	if amended[0].Parts[1].Question == nil || amended[0].Parts[1].Question.Key != "q1" {
		t.Fatalf("the phone shows the question %+v, want it still q1", amended[0].Parts[1].Question)
	}

	if crossed := phone.answer(sideAsk.ID, nil, "from the phone"); crossed.Error == nil || !protocol.Deref(crossed.Gone) {
		t.Fatalf("the phone answered an ask of another profile: %+v, want error with gone=true", crossed)
	}
	if result := phone.answer(asked.ID, []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Postgres"}}}, "Keep it boring."); result.Error != nil || result.Gone != nil {
		t.Fatalf("answering from the phone failed: %+v", result)
	}
	replied := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 && asks[0].Reply != nil })
	if !slices.Equal(replied[0].Reply.Answers[0].Picked, []string{"Postgres"}) || protocol.Deref(replied[0].Reply.Note) != "Keep it boring." || replied[0].Reply.AnsweredAt.IsZero() {
		t.Fatalf("after the answer the phone shows %+v, want the reply with Postgres and the note", replied)
	}
	if again := phone.answer(asked.ID, nil, "twice"); again.Error == nil || *again.Error != "this ask was already answered or withdrawn" || !protocol.Deref(again.Gone) {
		t.Fatalf("a second answer got %+v, want the desktop's refusal with gone=true", again)
	}

	typed := agent.Prompted()
	for _, want := range []string{asked.ID, "Answer: Postgres (the recommended choice)", "> Keep it boring."} {
		if !strings.Contains(typed, want) {
			t.Errorf("the agent was typed %q, missing %q", typed, want)
		}
	}
	shown := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 && m.Asks[0].Reply != nil })
	if protocol.Deref(shown.Asks[0].Reply.Note) != "Keep it boring." {
		t.Fatalf("the desktop shows the reply %+v, want the phone's", shown.Asks[0].Reply)
	}

	var followUp protocol.Ask
	if err := cli.RunCommand("ask", protocol.SessionID(asker), command.AskArgs{Markdown: cacheAsk, Re: asked.ID, BaseDir: w.Path("shop")}, &followUp); err != nil {
		t.Fatalf("follow-up ask: %v", err)
	}
	isFollowUp := func(a homegateway.HomeGatewayAsk) bool { return a.ID == followUp.ID }
	following := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return slices.ContainsFunc(asks, isFollowUp) })
	if re := following[slices.IndexFunc(following, isFollowUp)].Re; re == nil || re.AskID != asked.ID || protocol.Deref(re.Subject) != "Which store should keep the cache?" ||
		!strings.Contains(protocol.Deref(re.Answer), "Answer: Postgres") || re.AnsweredAt == nil || re.AnsweredAt.IsZero() {
		t.Fatalf("the phone shows the follow-up following %+v, want %s with its subject, answer and answer time", re, asked.ID)
	}
}

func TestAnAnswerAPhoneSendsRightBeforeItLeavesIsTaken(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	seed := plantSeed(t, w, "Add a discount field")
	asked, err := cli.AskOpen("s1", "", cacheAsk, "", w.Path("docs"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()

	noting := w.PauseAt(pausepoint.GardenCommitAnnouncing)
	phone.send(homegateway.HomeGatewaySeedNoteCommand{Cmd: "seed_note", RequestID: uuid.NewString(), SeedID: seed.ID, Body: "Start with the cart."})
	noting.Await()
	phone.send(homegateway.HomeGatewayAskAnswerCommand{
		Cmd: "ask_answer", RequestID: uuid.NewString(), AskID: asked.ID,
		Answers: []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
	})
	phone.leave()
	phone.dialsAgain()
	noting.Release()

	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		return len(m.Asks) == 1 && m.Asks[0].Reply != nil && slices.Equal(m.Asks[0].Reply.Answers[0].Picked, []string{"Postgres"})
	})
}

func TestHomeGatewayTellsThePhoneAnAskIsTooLargeForAFrame(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	seed := plantSeedAs(t, cli, asker, "Migrate the store")
	moveDelegationSeed(t, cli, asker, seed, "tend", "")
	long := strings.Repeat("A \"quoted\" line.\n", (64<<10-len(cacheAsk))/18) + cacheAsk
	asked, err := cli.AskOpen(protocol.SessionID(asker), seed, long, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask of %d bytes: %v", len(long), err)
	}

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	asks := phone.askList()
	if len(asks) != 1 || asks[0].ID != asked.ID || len(asks[0].Parts) != 0 || asks[0].TooLargeBytes == nil || asks[0].MaxFrameBytes == nil || *asks[0].TooLargeBytes <= *asks[0].MaxFrameBytes {
		t.Fatalf("the phone shows %+v, want the ask without parts, with its size past the frame's", asks)
	}

	angled, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "Angled", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	control, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "Control", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	angledNote := strings.Repeat("<", 11_000)
	answerBytes := func(note string) int {
		return len(testworld.PhoneFrame(t, homegateway.HomeGatewayAskAnswerCommand{Cmd: "ask_answer", RequestID: uuid.NewString(), AskID: control.ID, Note: &note}))
	}
	controlNote := strings.Repeat("\x01", (cloudlink.MaxMessageBytes-answerBytes(""))/(answerBytes("\x01")-answerBytes("")))
	for id, note := range map[string]string{angled.ID: angledNote, control.ID: controlNote} {
		if result := phone.answer(id, nil, note); result.Error != nil {
			t.Fatalf("answering %s: %s", id, *result.Error)
		}
	}
	answered := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool {
		return len(asks) == 3 && !slices.ContainsFunc(asks, func(a homegateway.HomeGatewayAsk) bool { return a.ID != asked.ID && a.Reply == nil })
	})
	byID := map[string]homegateway.HomeGatewayAsk{}
	for _, ask := range answered {
		byID[ask.ID] = ask
	}
	if shown := byID[angled.ID]; shown.TooLargeBytes != nil || protocol.Deref(shown.Reply.Note) != angledNote {
		t.Fatalf("the ask answered with 11,000 '<' arrived as %+v, want it whole with its note", shown.TooLargeBytes)
	}
	if shown := byID[control.ID]; shown.TooLargeBytes == nil || len(shown.Parts) != 0 || shown.Reply.Note != nil || shown.Reply.AnsweredAt.IsZero() {
		t.Fatalf("the ask whose note escapes past a frame arrived as %+v, want it answered and too large, without parts or note", shown)
	}
	phone.send(homegateway.HomeGatewayPing{Cmd: "ping"})
	var pong homegateway.HomeGatewayPong
	phone.next("pong", &pong)

	if closed := closeFromApp(app, asker); !closed.Accepted {
		t.Fatalf("the user's close of the asker: %+v", closed)
	}
	phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool {
		return slices.ContainsFunc(asks, func(a homegateway.HomeGatewayAsk) bool {
			return a.ID == asked.ID && a.TooLargeBytes != nil && protocol.Deref(a.Stranded)
		})
	})
}

func TestHomeGatewaySendsAnAsksImageInChunksAndSaysWhyOneCannotBeRead(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	side := createProfile(app, "Side")
	shop := w.Path("shop")
	asker := w.Spawn(app, fakeagent.Claude, shop)
	w.Launched(asker)
	image := func(name, data string) protocol.AskImage {
		return protocol.AskImage{Path: shop + "/" + name, DataBase64: base64.StdEncoding.EncodeToString([]byte(data))}
	}
	open := func(markdown string, images ...protocol.AskImage) string {
		t.Helper()
		asked, err := cli.AskOpen(protocol.SessionID(asker), "", markdown+"\n\n"+cacheAsk, "", shop, images...)
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		return asked.ID
	}
	shot := make([]byte, 100_000)
	for i := range shot {
		shot[i] = byte(i * 7)
	}
	board := open("![the board](shots/board.png) ![gone](gone.png) ![notes](notes.txt)", image("shots/board.png", string(shot)))
	named := open(`<img src="caf&eacute;.png"> <img src="a&amp;copy;.png">`, image("café.png", "cafe"), image("a&copy;.png", "escaped copy"))
	colliding := open(`<img src="a&amp;copy;.png"> <img src="a&copy;.png">`, image("a©.png", "copyright sign"))

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	phone.askList()

	var got []byte
	for offset := 0; ; {
		chunk, failed := phone.readImage(board, "shots/board.png", offset)
		if failed != nil {
			t.Fatalf("reading the board at %d: %s", offset, failed.Message)
		}
		data, err := base64.StdEncoding.DecodeString(chunk.DataBase64)
		if err != nil || chunk.Offset != offset || chunk.Size != len(shot) || chunk.MimeType != "image/png" || len(data) == 0 {
			t.Fatalf("chunk at %d = offset %d, size %d, %s, %d bytes (%v)", offset, chunk.Offset, chunk.Size, chunk.MimeType, len(data), err)
		}
		got = append(got, data...)
		offset += len(data)
		if offset == chunk.Size {
			break
		}
	}
	if !bytes.Equal(got, shot) {
		t.Fatalf("the phone assembled %d bytes that differ from the %d-byte image", len(got), len(shot))
	}

	for _, c := range []struct{ askID, src, want, failure string }{
		{board, "gone.png", "", "holds no copy of " + shop + "/gone.png"},
		{board, "notes.txt", "", "notes.txt is not a local image"},
		{board, "https://example.com/board.png", "", "https://example.com/board.png is not a local image"},
		{named, "café.png", "cafe", ""},
		{named, "a&copy;.png", "escaped copy", ""},
		{colliding, "a&copy;.png", "", "holds no copy of " + shop + "/a&copy;.png"},
		{colliding, "a©.png", "copyright sign", ""},
	} {
		chunk, failed := phone.readImage(c.askID, c.src, 0)
		data, _ := base64.StdEncoding.DecodeString(chunk.DataBase64)
		switch {
		case c.failure != "" && (failed == nil || !strings.Contains(failed.Message, c.failure)):
			t.Errorf("reading %s returned %q and error %+v, want an error containing %q", c.src, data, failed, c.failure)
		case c.failure == "" && failed != nil:
			t.Errorf("reading %s: %s", c.src, failed.Message)
		case c.failure == "" && string(data) != c.want:
			t.Errorf("reading %s returned %q, want %q", c.src, data, c.want)
		}
	}

	stranger := connectPhone(t, w, "stranger", string(side.ID))
	stranger.welcomed()
	stranger.askList()
	for _, src := range []string{"shots/board.png", "notes.txt"} {
		if _, failed := stranger.readImage(board, src, 0); failed == nil || failed.Message != "ask "+board+" is gone" {
			t.Errorf("a phone paired to another profile reading %s of %s got %+v, want the ask to read as gone", src, board, failed)
		}
	}
}

func (p *testPhone) readImage(askID, src string, offset int) (homegateway.HomeGatewayAskImageChunk, *homegateway.HomeGatewayAskImageError) {
	p.t.Helper()
	requestID := uuid.NewString()
	p.send(homegateway.HomeGatewayAskImage{Cmd: "ask_image", RequestID: requestID, AskID: askID, Src: src, Offset: offset})
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		frame := p.receive(guard, src)
		var head struct {
			Event     string `json:"event"`
			RequestID string `json:"request_id"`
		}
		_ = json.Unmarshal(frame, &head)
		if head.RequestID != requestID {
			continue
		}
		var chunk homegateway.HomeGatewayAskImageChunk
		var failed homegateway.HomeGatewayAskImageError
		if head.Event == "ask_image_error" {
			_ = json.Unmarshal(frame, &failed)
			return chunk, &failed
		}
		if err := json.Unmarshal(frame, &chunk); err != nil || head.Event != "ask_image_chunk" {
			p.t.Fatalf("the home answered %s, want a chunk or an error", frame)
		}
		return chunk, nil
	}
}

func TestHomeGatewayNamesTheMachineAndPathOfEachFileAnAskLinks(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	connectFarOutpost(t, w, app, answerTheFarHome)
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	if _, err := cli.AskOpen(protocol.SessionID(asker), "", "Read [the plan](notes/plan.md) and [its twin](far:/srv/plan.md).\n\n"+cacheAsk, "", w.Path("shop")); err != nil {
		t.Fatalf("ask: %v", err)
	}
	files := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 })[0].Files
	if len(files) != 2 || files[0].Text != "notes/plan.md" || files[0].Path != w.Path("shop")+"/notes/plan.md" || files[0].Machine == "" ||
		files[1] != (homegateway.HomeGatewayAskFile{Text: "far:/srv/plan.md", Machine: "far", Path: "/srv/plan.md"}) {
		t.Fatalf("the phone shows the files %+v, want the plan on the home's machine and its twin on far", files)
	}
	t.Logf("the phone shows the files %+v", files)
}

func TestHomeGatewayDowngradesConditionalQuestionsForOldPhonesAndServesThemToAPI15(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(asker)

	unconditional, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "Cache store", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	conditional, err := cli.AskOpen(protocol.SessionID(asker), "", conditionalNumericAsk, "Rollout settings", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}

	oldPhone := connectPhone(t, w, "phone-api14", app.SelectedProfile())
	oldPhone.hello(14)
	var oldWelcome homegateway.HomeGatewayWelcome
	oldPhone.next("welcome", &oldWelcome)
	if oldWelcome.API != 14 {
		t.Fatalf("old phone welcomed with api %d, want 14", oldWelcome.API)
	}
	oldAsks := oldPhone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 2 })
	oldByID := map[string]homegateway.HomeGatewayAsk{oldAsks[0].ID: oldAsks[0], oldAsks[1].ID: oldAsks[1]}
	if q := oldByID[unconditional.ID].Parts[1].Question; q == nil || q.Kind != homegateway.HomeGatewayAskQuestionKindOne {
		t.Fatalf("api 14 unconditional question = %+v, want kind one", q)
	}
	oldCond := oldByID[conditional.ID]
	if q := oldCond.Parts[1].Question; q == nil || q.Kind != homegateway.HomeGatewayAskQuestionKindOne || len(q.When) != 0 {
		t.Fatalf("api 14 mode question = %+v, want unconditional kind one", q)
	}
	if q := oldCond.Parts[2].Question; q == nil || q.Kind != homegateway.HomeGatewayAskQuestionKindUnknown || len(q.When) != 0 || q.Number != nil {
		t.Fatalf("api 14 conditional numeric question = %+v, want kind unknown with no when/number", q)
	}
	if q := oldCond.Parts[3].Question; q == nil || q.Kind != homegateway.HomeGatewayAskQuestionKindUnknown || len(q.When) != 0 {
		t.Fatalf("api 14 conditional file question = %+v, want kind unknown with no when", q)
	}

	newPhone := connectPhone(t, w, "phone-api15", app.SelectedProfile())
	newPhone.hello(15)
	var newWelcome homegateway.HomeGatewayWelcome
	newPhone.next("welcome", &newWelcome)
	if newWelcome.API != 15 {
		t.Fatalf("new phone welcomed with api %d, want 15", newWelcome.API)
	}
	newAsks := newPhone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 2 })
	newByID := map[string]homegateway.HomeGatewayAsk{newAsks[0].ID: newAsks[0], newAsks[1].ID: newAsks[1]}
	newCond := newByID[conditional.ID]
	workers := newCond.Parts[2].Question
	if workers == nil || workers.Kind != homegateway.HomeGatewayAskQuestionKindNumber ||
		len(workers.When) != 1 || workers.When[0] != (homegateway.HomeGatewayAskWhen{Key: "mode", Op: homegateway.HomeGatewayAskWhenOpEq, Value: "Custom"}) ||
		workers.Number == nil || !protocol.Deref(workers.Number.Integer) || protocol.Deref(workers.Number.Min) != 1 || protocol.Deref(workers.Number.Max) != 16 {
		t.Fatalf("api 15 workers question = %+v, want number(int 1..16) with when mode=Custom", workers)
	}

	if res := newPhone.answer(conditional.ID, []homegateway.HomeGatewayAskAnswer{
		{Key: "mode", Picked: []string{"Custom"}},
		{Key: "workers", Picked: []string{}, Text: protocol.Ptr("8")},
	}, ""); res.Error != nil {
		t.Fatalf("answering conditional numeric ask from api 15 phone: %s", *res.Error)
	}
	typed := agent.Prompted()
	for _, want := range []string{"## 1. Which rollout mode?\n\nAnswer: Custom", "## 2. How many workers?\n\nAnswer: 8"} {
		if !strings.Contains(typed, want) {
			t.Errorf("agent typed %q, missing %q", typed, want)
		}
	}
}
