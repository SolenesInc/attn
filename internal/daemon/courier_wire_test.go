package daemon_test

import (
	"encoding/json"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/timeline/timelinetest"
)

type chatRow struct {
	Tag    string `json:"_tag"`
	ID     string `json:"id"`
	Entry  int64  `json:"entry"`
	Work   string `json:"work"`
	Kind   string `json:"kind"`
	Text   string `json:"text"`
	Ask    string `json:"ask"`
	Event  string `json:"event"`
	Author struct {
		ID string `json:"id"`
	} `json:"author"`
	Status     string                `json:"status"`
	Outcome    string                `json:"outcome"`
	Failure    *protocol.ChatFailure `json:"failure"`
	NotStarted bool                  `json:"notStarted"`
	Harness    string                `json:"harness"`
	From       int64                 `json:"from"`
	To         int64                 `json:"to"`
	RequestID  string                `json:"requestId"`
	Subject    string                `json:"subject"`
	Summary    string                `json:"summary"`
	At         int64                 `json:"at"`
	Ms         int64                 `json:"ms"`
	Waiting    int                   `json:"waiting"`
	Approval   *struct {
		State    string                 `json:"state"`
		Commands [][]string             `json:"commands"`
		Choices  [][]int                `json:"choices"`
		Pick     *int                   `json:"pick"`
		Command  string                 `json:"command"`
		Choice   string                 `json:"choice"`
		Rule     *protocol.ApprovalRule `json:"rule"`
		Words    string                 `json:"words"`
		Reason   string                 `json:"reason"`
	} `json:"approval"`
	Withdrawn []struct {
		Text string `json:"text"`
	} `json:"withdrawn"`
	Back       *protocol.ChatBack     `json:"back"`
	Files      *int                   `json:"files"`
	Turns      int                    `json:"turns"`
	BringsBack bool                   `json:"brings_back"`
	Note       string                 `json:"note"`
	Said       string                 `json:"said"`
	Versions   []int                  `json:"versions"`
	Restored   *protocol.ChatRestored `json:"restored"`
	Of         struct {
		Data json.RawMessage `json:"data"`
	} `json:"of"`
	Module      string          `json:"module"`
	Screen      string          `json:"screen"`
	CardSubject json.RawMessage `json:"-"`
	// Source is the from of an attn row.
	Source protocol.ChatFrom `json:"-"`
}

// failed is the failure of a row that ends a run, and a failure with no kind on any other row.
func (r chatRow) failed() protocol.ChatFailure {
	return protocol.Deref(r.Failure)
}

func (r *chatRow) UnmarshalJSON(raw []byte) error {
	type plain chatRow
	var shape struct {
		plain
		Subject json.RawMessage `json:"subject"`
		From    json.RawMessage `json:"from"`
	}
	if err := json.Unmarshal(raw, &shape); err != nil {
		return err
	}
	*r = chatRow(shape.plain)
	if len(shape.From) > 0 {
		var from any = &r.From
		if r.Tag == "attn" {
			from = &r.Source
		}
		if err := json.Unmarshal(shape.From, from); err != nil {
			return err
		}
	}
	if len(shape.Subject) > 0 && shape.Subject[0] == '"' {
		return json.Unmarshal(shape.Subject, &r.Subject)
	}
	r.CardSubject = shape.Subject
	return nil
}

// courierLink is what a screen follows a chat over: the app's WebSocket, or a phone's Home Gateway.
type courierLink interface {
	watchCourier(session, id string, resume *int)
	awaitCourier(id string) protocol.CourierFrame
	ackCourier(id string, applied int)
}

type appLink struct{ *testworld.Peer }

func (a appLink) watchCourier(session, id string, resume *int) {
	a.Send(protocol.ChatWatchMessage{Cmd: protocol.CmdChatWatch, SessionID: protocol.SessionID(session), Courier: id, Resume: resume})
}

func (a appLink) awaitCourier(id string) protocol.CourierFrame {
	a.T.Helper()
	return testworld.Await(a.Peer, testworld.EventCourierFrame, func(e protocol.CourierFrame) bool { return e.Courier == id })
}

func (a appLink) ackCourier(id string, applied int) {
	a.Send(protocol.CourierAckMessage{Cmd: protocol.CmdCourierAck, Courier: id, Applied: applied})
}

type chatScreen struct {
	t        *testing.T
	link     courierLink
	courier  string
	held     map[string]any
	rows     []chatRow
	n        int
	inflater courier.Inflater
	allowed  []string
}

func watchChat(t *testing.T, app *testworld.Peer, session, id string, resume *int) *chatScreen {
	t.Helper()
	return watchChatOver(t, appLink{app}, session, id, resume)
}

func watchChatOver(t *testing.T, link courierLink, session, id string, resume *int) *chatScreen {
	t.Helper()
	link.watchCourier(session, id, resume)
	return &chatScreen{t: t, link: link, courier: id}
}

// resumeOn is the screen coming back on another connection with its courier, its number and what it inflated.
func (s *chatScreen) resumeOn(app *testworld.Peer, session string) *chatScreen {
	s.t.Helper()
	return s.resumeOver(appLink{app}, session)
}

func (s *chatScreen) resumeOver(link courierLink, session string) *chatScreen {
	s.t.Helper()
	back := watchChatOver(s.t, link, session, s.courier, protocol.Ptr(s.n))
	back.rows, back.n, back.inflater = slices.Clone(s.rows), s.n, s.inflater
	held, err := json.Marshal(s.held)
	if err != nil {
		s.t.Fatal(err)
	}
	if err := json.Unmarshal(held, &back.held); err != nil {
		s.t.Fatal(err)
	}
	return back
}

func (s *chatScreen) received() protocol.CourierFrame {
	s.t.Helper()
	return s.link.awaitCourier(s.courier)
}

func (s *chatScreen) next() protocol.CourierFrame {
	s.t.Helper()
	event := s.received()
	s.apply(event)
	return event
}

func (s *chatScreen) apply(event protocol.CourierFrame) {
	s.t.Helper()
	if !event.Fresh && event.N != s.n+1 {
		s.t.Fatalf("chat message %d followed %d", event.N, s.n)
	}
	load, err := s.inflater.Inflate(event.Load, event.Fresh)
	if err != nil {
		s.t.Fatalf("chat message %d does not inflate: %v", event.N, err)
	}
	var items []map[string]any
	if err := json.Unmarshal(load, &items); err != nil {
		s.t.Fatalf("chat message %d items: %v: %s", event.N, err, load)
	}
	for _, item := range items {
		switch item["_tag"] {
		case "timeline":
			s.held, _ = item["timeline"].(map[string]any)
		case "change":
			ops, _ := item["ops"].([]any)
			if err := timelinetest.Apply(s.held, ops); err != nil {
				s.t.Fatalf("chat message %d does not apply: %v", event.N, err)
			}
		}
	}
	rows, err := json.Marshal(s.held["rows"])
	if err != nil {
		s.t.Fatal(err)
	}
	s.rows = nil
	if err := json.Unmarshal(rows, &s.rows); err != nil {
		s.t.Fatalf("chat message %d rows: %v", event.N, err)
	}
	s.rows = drawnRows(s.rows)
	s.n = event.N
}

func (s *chatScreen) ack(n int) {
	s.link.ackCourier(s.courier, n)
}

// awaitRow acknowledges what the screen applied until a row that match accepts arrives.
func (s *chatScreen) awaitRow(match func(chatRow) bool) chatRow {
	s.t.Helper()
	for {
		if i := slices.IndexFunc(s.rows, match); i >= 0 {
			return s.rows[i]
		}
		s.ack(s.n)
		s.next()
	}
}

// opened is the rows the chat opens on.
func (s *chatScreen) opened() []chatRow {
	s.t.Helper()
	s.next()
	return s.rows
}

func (s *chatScreen) entries() []int64 {
	var entries []int64
	for _, row := range s.rows {
		entries = append(entries, row.Entry)
	}
	return entries
}

func chatTurn(t *testing.T, app *testworld.Peer, session, request, words string) {
	t.Helper()
	mark := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
	turnEnded(app, session, mark)
}

func idleChat(t *testing.T, w *world, app *testworld.Peer) string {
	t.Helper()
	return acpChatFake(fakeagent.Codex).idle(t, w, app)
}

func allChatRows(t *testing.T, app *testworld.Peer, session string) int {
	t.Helper()
	return len(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows)
}

func TestACourierSendsAheadOnlyWithinItsBudgetAndCatchesASilentScreenUpInOneChange(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := idleChat(t, w, app)

	screen := watchChat(t, app, session, "screen-1", nil)
	unacknowledged := len(screen.next().Load)
	for i := range 4 {
		chatTurn(t, app, session, "words-"+strconv.Itoa(i), testworld.Incompressible(uint64(i), 9000))
	}
	for unacknowledged < courier.SendAhead {
		if screen.n >= courier.MessagesAhead {
			t.Fatalf("the courier sent %d messages with %d bytes unacknowledged, want the %d-byte budget reached first", screen.n, unacknowledged, courier.SendAhead)
		}
		unacknowledged += len(screen.next().Load)
	}

	held := screen.n
	screen.ack(held)
	caughtUp := screen.next()
	if caughtUp.N != held+1 || caughtUp.Fresh {
		t.Fatalf("after the screen acknowledged %d it got n %d fresh %v, want one change numbered %d", held, caughtUp.N, caughtUp.Fresh, held+1)
	}
	if got, want := len(screen.rows), allChatRows(t, app, session); got != want {
		t.Errorf("one change after the acknowledgement left the screen with %d rows, want every row of the chat, %d", got, want)
	}
}

func TestACourierSendsAScreenThatFallsBehindAtMostItsMessagesAheadAndThenOneChange(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := idleChat(t, w, app)

	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	for i := 0; screen.n < courier.MessagesAhead; i++ {
		words := "turn " + strconv.Itoa(i)
		chatTurn(t, app, session, "words-"+strconv.Itoa(i), words)
		for screen.n < courier.MessagesAhead && !slices.ContainsFunc(screen.rows, func(r chatRow) bool { return r.Text == "you said: "+words }) {
			screen.next()
		}
	}
	for i := range 2 {
		chatTurn(t, app, session, "after-"+strconv.Itoa(i), "after "+strconv.Itoa(i))
	}

	screen.ack(screen.n)
	caughtUp := screen.next()
	if caughtUp.N != courier.MessagesAhead+1 || caughtUp.Fresh {
		t.Fatalf("after the screen acknowledged %d it got n %d fresh %v, want one change numbered %d", courier.MessagesAhead, caughtUp.N, caughtUp.Fresh, courier.MessagesAhead+1)
	}
	if got, want := len(screen.rows), allChatRows(t, app, session); got != want {
		t.Errorf("one change after the acknowledgement left the screen with %d rows, want every row of the chat, %d", got, want)
	}
}

func TestAResumedCourierResendsWhatTheScreenReceivedButNeverAppliedAsItsStreamGoesOn(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			sender := w.App()
			session := fake.idle(t, w, app)
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.ack(screen.next().N)
			opened := len(screen.rows)
			fake.activity(t, w, sender, session)
			for len(screen.rows) < opened+fake.activityRows {
				screen.ack(screen.next().N)
			}
			applied, held := screen.n, len(screen.rows)

			fake.activity(t, w, sender, session)
			if unapplied := screen.received(); unapplied.N != applied+1 {
				t.Fatalf("the change after n %d came as n %d", applied, unapplied.N)
			}
			app.Close()
			fake.activity(t, w, sender, session)

			back := screen.resumeOn(w.App(), session)
			gap := back.next()
			if gap.N != applied+1 || gap.Fresh {
				t.Fatalf("the resumed courier sent n %d fresh %v, want the gap as n %d", gap.N, gap.Fresh, applied+1)
			}
			back.ack(gap.N)
			for len(back.rows) < held+2*fake.activityRows {
				back.ack(back.next().N)
			}
			if got, want := len(back.rows), held+2*fake.activityRows; got != want || !slices.IsSorted(back.entries()) {
				t.Errorf("after resuming from n %d the screen inflated %d rows, entries %v, want %d in order", applied, got, back.entries(), want)
			}
			last := back.n
			fake.activity(t, w, sender, session)
			if after := back.next(); after.N != last+1 {
				t.Errorf("the resumed courier went on with n %d, want n %d", after.N, last+1)
			}
			for len(back.rows) < held+3*fake.activityRows {
				back.ack(back.n)
				back.next()
			}
			if got, want := len(back.rows), held+3*fake.activityRows; got != want || !slices.IsSorted(back.entries()) {
				t.Errorf("the resumed courier went on to %d rows, entries %v, want %d in order", got, back.entries(), want)
			}
		})
	}
}

func TestAScreenThatComesBackAfterTheGraceTimeGetsAFreshTimeline(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	sender := w.App()
	session := idleChat(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)
	chatTurn(t, sender, session, "words-1", "call 1")
	screen.awaitRow(func(r chatRow) bool { return r.Text == "made 1 calls" })

	app.Close()
	w.awaitTimer(courier.GraceTimer)
	w.clock.Fire(courier.GraceTimer)

	back := watchChat(t, w.App(), session, "screen-1", protocol.Ptr(screen.n))
	if fresh := back.next(); fresh.N != 1 || !fresh.Fresh || len(back.rows) != len(screen.rows) {
		t.Errorf("a courier resumed past the grace time sent n %d fresh %v with %d rows, want a fresh n 1 with the %d rows of the chat", fresh.N, fresh.Fresh, len(back.rows), len(screen.rows))
	}
}

type chatRowsPage struct {
	Rows   []chatRow `json:"rows"`
	Before int64     `json:"before"`
}

func chatRowsFrames(log []json.RawMessage) int {
	frames := 0
	for _, raw := range log {
		var reply struct {
			Event string `json:"event"`
		}
		if json.Unmarshal(raw, &reply) == nil && reply.Event == testworld.EventChatRowsFrame {
			frames++
		}
	}
	return frames
}

func readChatRows(t *testing.T, app *testworld.Peer, msg protocol.ChatRowsMessage) chatRowsPage {
	t.Helper()
	raw, failure := testworld.ChatRows(app, msg)
	if failure != "" {
		t.Fatalf("chat_rows failed: %s", failure)
	}
	var page chatRowsPage
	if err := json.Unmarshal(raw, &page); err != nil {
		t.Fatalf("chat_rows page: %v: %s", err, raw)
	}
	page.Rows = drawnRows(page.Rows)
	return page
}

// drawnRows are the rows the desktop draws: the boundary after an answered run is not one of them.
func drawnRows(rows []chatRow) []chatRow {
	return slices.DeleteFunc(rows, func(r chatRow) bool { return r.Tag == "turn" })
}

func rowIDs(rows []chatRow) []string {
	var ids []string
	for _, row := range rows {
		ids = append(ids, row.Tag+":"+row.ID)
	}
	return ids
}

func TestChatRowsReadsAPageARangeAndAWorkRowOfTheChat(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "call 3")
	idleRows(t, app, session, 0)
	chatTurn(t, app, session, "words-1", "call 2")
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	rows := screen.rows
	if got := strings.Join(rowTexts(rows), " | "); len(rows) != 6 || rows[1].Tag != "work" || rows[4].Tag != "work" {
		t.Fatalf("the chat shows %q, want two runs, each folding its calls into a work row", got)
	}
	id := protocol.SessionID(session)

	mark := app.EventCount()
	page := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, Limit: protocol.Ptr(1)})
	if frames := chatRowsFrames(app.Log()[mark:]); frames != 1 {
		t.Errorf("a read came in %d frames, want its page whole in 1", frames)
	}
	if got, want := rowIDs(page.Rows), rowIDs(rows[3:]); !slices.Equal(got, want) || page.Before == 0 {
		t.Errorf("a page of 1 read %v before %d, want the whole last run %v and where it begins", got, page.Before, want)
	}
	before := int(page.Before)
	earlier := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, To: &before, Limit: protocol.Ptr(1)})
	if got, want := rowIDs(earlier.Rows), rowIDs(rows[:3]); !slices.Equal(got, want) || earlier.Before != 0 {
		t.Errorf("the page before %d read %v before %d, want the first run %v and nothing before it", before, got, earlier.Before, want)
	}
	work := rows[1]
	from, to := int(work.From), int(work.To)
	ranged := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, From: &from, To: &to})
	if got, want := rowIDs(ranged.Rows), rowIDs(rows[1:2]); !slices.Equal(got, want) {
		t.Errorf("the range %d to %d read %v, want the work row of its calls, %v", from, to, got, want)
	}
	calls := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, From: &from, To: &to, Work: protocol.Ptr(work.ID)})
	if len(calls.Rows) != 3 || slices.ContainsFunc(calls.Rows, func(r chatRow) bool { return r.Tag != "call" }) {
		t.Errorf("work row %s read %q, want the 3 calls it stands for", work.ID, rowTexts(calls.Rows))
	}
}

func chatRowsFailure(app *testworld.Peer, session string) string {
	app.T.Helper()
	_, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)})
	return failure
}

func courierEnded(app *testworld.Peer, id string) protocol.CourierEndedEvent {
	app.T.Helper()
	return testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == id })
}

func TestAChatOfAnotherProfileAnswersAsIfItDidNotExist(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := createProfile(app, "Side")
	sideApp := w.AppOn(side.ID)
	session := idleChat(t, w, sideApp)
	watchChat(t, sideApp, session, "side-screen", nil).next()
	missing := uuid.NewString()
	asIfMissing := func(answer string) string { return strings.ReplaceAll(answer, missing, session) }

	watchChat(t, app, missing, "missing-screen", nil)
	absent := courierEnded(app, "missing-screen")
	watchChat(t, app, session, "foreign-screen", nil)
	foreign := courierEnded(app, "foreign-screen")
	if foreign.Reason != asIfMissing(absent.Reason) || strings.Contains(foreign.Reason, side.ID) {
		t.Errorf("chat_watch of profile %s's chat from another profile ended with %q, want what a missing session gets, %q", side.ID, foreign.Reason, asIfMissing(absent.Reason))
	}

	absentRows, foreignRows := chatRowsFailure(app, missing), chatRowsFailure(app, session)
	if foreignRows == "" || foreignRows != asIfMissing(absentRows) || strings.Contains(foreignRows, side.ID) {
		t.Errorf("chat_rows of profile %s's chat from another profile failed with %q, want what a missing session gets, %q", side.ID, foreignRows, absentRows)
	}
	if failure := chatRowsFailure(sideApp, session); failure != "" {
		t.Errorf("chat_rows from the chat's own profile failed: %s", failure)
	}
}

func TestSwitchingProfileEndsTheCouriersOfChatsOutsideItAtOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	home := app.SelectedProfile()
	side := createProfile(app, "Side")
	session := idleChat(t, w, app)
	first := watchChat(t, app, session, "screen-1", nil)
	first.ack(first.next().N)
	second := watchChat(t, app, session, "screen-2", nil)
	second.ack(second.next().N)

	selectProfile(app, home)
	chatTurn(t, app, session, "words-1", "still in its profile")
	for _, screen := range []*chatScreen{first, second} {
		screen.awaitRow(func(r chatRow) bool { return r.Text == "you said: still in its profile" })
	}

	selectProfile(app, side.ID)
	for _, id := range []string{"screen-1", "screen-2"} {
		if ended := courierEnded(app, id); strings.Contains(ended.Reason, home) {
			t.Errorf("courier %s ended with %q, which names the profile it left", id, ended.Reason)
		}
	}
}

func TestAChatRowsReplyInFlightWhenTheClientLeavesTheChatsProfileIsNotSent(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	read := w.PauseAt(pausepoint.ChatRowsRead)
	app := w.App()
	side := createProfile(app, "Side")
	session := idleChat(t, w, app)
	sideSession := idleChat(t, w, w.AppOn(side.ID))

	held := "held-read"
	app.Send(protocol.ChatRowsMessage{Cmd: protocol.CmdChatRows, SessionID: protocol.SessionID(session), RequestID: &held})
	read.Await()
	selectProfile(app, side.ID)
	read.Release()
	if failure := chatRowsFailure(app, sideSession); failure != "" {
		t.Fatalf("chat_rows of the chat in the profile the client switched to failed: %s", failure)
	}
	for _, raw := range app.Log() {
		var reply struct {
			Event     string `json:"event"`
			RequestID string
			Request   *string `json:"request_id"`
		}
		if json.Unmarshal(raw, &reply) == nil && (reply.Event == testworld.EventChatRowsFrame && reply.RequestID == held || reply.Event == protocol.EventChatRowsResult && protocol.Deref(reply.Request) == held) {
			t.Errorf("the client got the chat_rows reply of a chat in the profile it left: %s", raw)
		}
	}
}

func TestAClientThatSwitchesProfileWhileACourierOpensGetsNothingMoreOfThatChat(t *testing.T) {
	for _, after := range []struct {
		name string
		back bool
	}{{"and stays away", false}, {"and comes back", true}} {
		t.Run(after.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			carried := w.PauseAt(pausepoint.ChatWatchCarried)
			app := w.App()
			sender := w.App()
			home := app.SelectedProfile()
			side := createProfile(app, "Side")
			session := idleChat(t, w, app)
			screen := watchChat(t, app, session, "screen-1", nil)
			carried.Await()
			screen.next()

			selectProfile(app, side.ID)
			if after.back {
				selectProfile(app, home)
			}
			switched := app.EventCount()
			chatTurn(t, sender, session, "words-1", "after the switch")
			carried.Release()
			courierEnded(app, "screen-1")
			for _, raw := range app.Log()[switched:] {
				var event struct {
					Event   string `json:"event"`
					Courier string
				}
				if json.Unmarshal(raw, &event) == nil && event.Event == testworld.EventCourierFrame && event.Courier == "screen-1" {
					t.Errorf("the client got a courier message of the watch its switch ended: %s", raw)
				}
			}
		})
	}
}

func TestAnAcknowledgementSentWhileACourierOpensReachesIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	carried := w.PauseAt(pausepoint.ChatWatchCarried)
	app := w.App()
	session := idleChat(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	carried.Await()
	unacknowledged := len(screen.next().Load)
	for i := range 4 {
		chatTurn(t, app, session, "words-"+strconv.Itoa(i), testworld.Incompressible(uint64(i), 9000))
	}
	for unacknowledged < courier.SendAhead {
		unacknowledged += len(screen.next().Load)
	}

	held := screen.n
	screen.ack(held)
	want := allChatRows(t, app, session)
	carried.Release()
	if caughtUp := screen.next(); caughtUp.N != held+1 || len(screen.rows) != want {
		t.Errorf("after an acknowledgement of %d sent before the courier opened it sent n %d holding %d rows, want n %d with all %d rows", held, caughtUp.N, len(screen.rows), held+1, want)
	}
}

func TestACourierThatOpensAfterItsClientLeftWaitsTheGraceTimeForItToComeBack(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	carried := w.PauseAt(pausepoint.ChatWatchCarried)
	disconnected := w.PassesOf(pausepoint.PtySizesReleased)
	app := w.App()
	sender := w.App()
	session := idleChat(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	carried.Await()
	screen.next()

	app.Close()
	<-disconnected
	carried.Release()
	w.awaitTimer(courier.GraceTimer)

	chatTurn(t, sender, session, "words-1", "while away")
	back := screen.resumeOn(w.App(), session)
	if gap := back.next(); gap.N != screen.n+1 || gap.Fresh {
		t.Errorf("the client came back to n %d fresh %v, want the gap as n %d", gap.N, gap.Fresh, screen.n+1)
	}
}

func TestClosingAChatsSessionEndsItsCourier(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := idleChat(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == "screen-1" })
}
