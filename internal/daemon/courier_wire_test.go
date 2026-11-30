package daemon_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

type chatRow struct {
	Tag   string `json:"_tag"`
	Entry int64  `json:"entry"`
	Work  string `json:"work"`
	Kind  string `json:"kind"`
	Of    struct {
		Data json.RawMessage `json:"data"`
	} `json:"of"`
}

type chatItem struct {
	Tag      string `json:"_tag"`
	Timeline struct {
		Rows  []chatRow `json:"rows"`
		State struct {
			Status string `json:"status"`
		} `json:"state"`
	} `json:"timeline"`
	Ops []json.RawMessage `json:"ops"`
}

type chatScreen struct {
	t        *testing.T
	app      *testworld.Peer
	courier  string
	rows     []chatRow
	n        int
	inflater courier.Inflater
}

func watchChat(t *testing.T, app *testworld.Peer, session, id string, resume *int) *chatScreen {
	t.Helper()
	app.Send(protocol.ChatWatchMessage{Cmd: protocol.CmdChatWatch, SessionID: protocol.SessionID(session), Courier: id, Resume: resume})
	return &chatScreen{t: t, app: app, courier: id}
}

// resumeOn is the screen coming back on another connection with its courier, its number and what it inflated.
func (s *chatScreen) resumeOn(app *testworld.Peer, session string) *chatScreen {
	s.t.Helper()
	back := watchChat(s.t, app, session, s.courier, protocol.Ptr(s.n))
	back.rows, back.n, back.inflater = slices.Clone(s.rows), s.n, s.inflater
	return back
}

func (s *chatScreen) received() protocol.CourierFrame {
	s.t.Helper()
	return testworld.Await(s.app, testworld.EventCourierFrame, func(e protocol.CourierFrame) bool { return e.Courier == s.courier })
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
	var items []chatItem
	if err := json.Unmarshal(load, &items); err != nil {
		s.t.Fatalf("chat message %d items: %v: %s", event.N, err, load)
	}
	for _, item := range items {
		switch item.Tag {
		case "timeline":
			s.rows = item.Timeline.Rows
		case "change":
			for _, raw := range item.Ops {
				var op []json.RawMessage
				_ = json.Unmarshal(raw, &op)
				var kind string
				_ = json.Unmarshal(op[0], &kind)
				if kind != "p" {
					continue
				}
				var inserted []chatRow
				if err := json.Unmarshal(op[4], &inserted); err != nil {
					s.t.Fatalf("splice in chat message %d: %v", event.N, err)
				}
				s.rows = append(s.rows, inserted...)
			}
		}
	}
	s.n = event.N
}

func (s *chatScreen) ack(n int) {
	s.app.Send(protocol.CourierAckMessage{Cmd: protocol.CmdCourierAck, Courier: s.courier, Applied: n})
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

func (s *chatScreen) entries() []int64 {
	var entries []int64
	for _, row := range s.rows {
		entries = append(entries, row.Entry)
	}
	return entries
}

func chatSession(t *testing.T, w *world, app *testworld.Peer) (string, string, *fakeagent.AppServer) {
	t.Helper()
	session, server := sigmaChat(t, w, app)
	server.Started(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return session, session, server
}

func bashCall(output string) fakeagent.ServerToolCall {
	return fakeagent.ServerToolCall{Name: "bash", Input: map[string]any{"command": "make test"}, Output: output}
}

func TestACourierOpensWithAFreshTimelineNumberedOneAndFollowsItsChangesInOrder(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)

	screen := watchChat(t, app, session, "screen-1", nil)
	first := screen.next()
	if first.N != 1 || !first.Fresh {
		t.Fatalf("first chat message = n %d fresh %v, want n 1 fresh", first.N, first.Fresh)
	}
	opened := len(screen.rows)
	screen.ack(1)
	for i := range 3 {
		server.ToolCall(conversation, bashCall("ok"))
		for len(screen.rows) < opened+2*(i+1) {
			screen.ack(screen.next().N)
		}
	}
	if got := len(screen.rows); got != opened+6 {
		t.Fatalf("screen holds %d rows after three calls, want %d", got, opened+6)
	}
	if !slices.IsSorted(screen.entries()) {
		t.Errorf("rows arrived out of order: entries %v", screen.entries())
	}
}

func TestACourierSendsAheadOnlyWithinItsBudgetAndCatchesASilentScreenUpInOneChange(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)

	screen := watchChat(t, app, session, "screen-1", nil)
	unacknowledged := len(screen.next().Load)
	opened := len(screen.rows)
	const calls = 40
	for i := range calls {
		server.ToolCall(conversation, bashCall(testworld.Incompressible(uint64(i), 1700)))
	}
	sent := server.TimelineHeld(conversation)

	for screen.n < sent-1 {
		unacknowledged += len(screen.next().Load)
	}
	if unacknowledged >= courier.SendAhead {
		t.Errorf("the owner asked for message %d with %d bytes unacknowledged, past the %d-byte budget", sent, unacknowledged, courier.SendAhead)
	}
	if unacknowledged += len(screen.next().Load); unacknowledged < courier.SendAhead {
		t.Errorf("the server held a change with %d bytes unacknowledged, under the %d-byte budget", unacknowledged, courier.SendAhead)
	}

	screen.ack(sent)
	caughtUp := screen.next()
	if caughtUp.N != sent+1 || caughtUp.Fresh {
		t.Fatalf("after the screen acknowledged %d it got n %d fresh %v, want one change numbered %d", sent, caughtUp.N, caughtUp.Fresh, sent+1)
	}
	if got, want := len(screen.rows), opened+2*calls; got != want {
		t.Errorf("one change after the acknowledgement left the screen with %d rows, want every row of the chat, %d", got, want)
	}
}

func TestAScreenThatComesBackWithItsCourierAndNumberGetsOnlyWhatItMissed(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)
	server.ToolCall(conversation, bashCall("ok"))
	screen.ack(screen.next().N)
	held := len(screen.rows)

	app.Close()
	server.ToolCall(conversation, bashCall("missed while away"))
	back := screen.resumeOn(w.App(), session)
	gap := back.next()
	if gap.N != screen.n+1 || gap.Fresh {
		t.Fatalf("the resumed courier sent n %d fresh %v, want the gap as n %d", gap.N, gap.Fresh, screen.n+1)
	}
	if got := len(back.rows); got != held+2 {
		t.Errorf("after the gap the screen holds %d rows, want %d", got, held+2)
	}
	back.ack(gap.N)
	server.ToolCall(conversation, bashCall("after the return"))
	if after := back.next(); after.N != gap.N+1 || len(back.rows) != held+4 {
		t.Errorf("the resumed courier went on with n %d and %d rows, want n %d and %d rows", after.N, len(back.rows), gap.N+1, held+4)
	}
}

func TestAResumedCourierResendsWhatTheScreenReceivedButNeverAppliedAsItsStreamGoesOn(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)
	server.ToolCall(conversation, bashCall("the same output each time"))
	screen.ack(screen.next().N)
	applied, held := screen.n, len(screen.rows)

	server.ToolCall(conversation, bashCall("the same output each time"))
	if unapplied := screen.received(); unapplied.N != applied+1 {
		t.Fatalf("the change after n %d came as n %d", applied, unapplied.N)
	}
	app.Close()
	server.ToolCall(conversation, bashCall("the same output each time"))

	back := screen.resumeOn(w.App(), session)
	for len(back.rows) < held+4 {
		back.ack(back.next().N)
	}
	if got, want := len(back.rows), held+4; got != want || !slices.IsSorted(back.entries()) {
		t.Errorf("after resuming from n %d the screen inflated %d rows, entries %v, want %d in order", applied, got, back.entries(), want)
	}
}

func TestAScreenThatComesBackAfterTheGraceTimeGetsAFreshTimeline(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)
	server.ToolCall(conversation, bashCall("ok"))
	screen.ack(screen.next().N)

	app.Close()
	w.awaitTimer(courier.GraceTimer)
	w.clock.Fire(courier.GraceTimer)
	server.TimelineUnwatched(conversation)

	back := watchChat(t, w.App(), session, "screen-1", protocol.Ptr(screen.n))
	if fresh := back.next(); fresh.N != 1 || !fresh.Fresh || len(back.rows) != len(screen.rows) {
		t.Errorf("a courier resumed past the grace time sent n %d fresh %v with %d rows, want a fresh n 1 with the %d rows of the chat", fresh.N, fresh.Fresh, len(back.rows), len(screen.rows))
	}
}

func TestACourierStartsFreshAfterTheOwnerRestarts(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t, fakeagent.Sigma)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	app := w.App()
	session, _, _ := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)

	w.restart()
	rejoinAppServer(t, w, fakeagent.Sigma)
	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	back := watchChat(t, app, session, "screen-1", protocol.Ptr(screen.n))
	if fresh := back.next(); fresh.N != 1 || !fresh.Fresh || len(back.rows) != len(screen.rows) {
		t.Errorf("a courier resumed after the owner restarted sent n %d fresh %v with %d rows, want a fresh n 1 with the %d rows of the chat", fresh.N, fresh.Fresh, len(back.rows), len(screen.rows))
	}
}

func TestACourierStartsFreshWithItsNumbersGoingOnWhenItsSigmaServerComesBack(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	launched := w.AppServers(fakeagent.Sigma)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)
	server.ToolCall(conversation, bashCall("before the crash"))
	screen.ack(screen.next().N)
	before, rows := screen.n, len(screen.rows)

	server.Crash()
	server = w.AppServerAfter(fakeagent.Sigma, launched)
	server.ToolCall(conversation, bashCall("after the crash"))

	back := screen.next()
	if back.N != before+1 || !back.Fresh {
		t.Fatalf("after its Sigma server came back the courier sent n %d fresh %v, want a fresh n %d", back.N, back.Fresh, before+1)
	}
	screen.ack(back.N)
	for len(screen.rows) < rows+2 {
		screen.ack(screen.next().N)
	}
	if len(screen.rows) != rows+2 {
		t.Errorf("the screen holds %d rows, want the %d it had and the 2 of the call after the crash", len(screen.rows), rows)
	}
	if watches := server.TimelineWatches(conversation); watches != 1 {
		t.Errorf("the Sigma server that came back was asked for %d timeline watches, want 1", watches)
	}
}

func TestACourierWatchesAgainWhenSigmaEndsItsWatchAndEndsWhenTheNextWatchEndsAtOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)

	server.EndTimeline(conversation, false)
	again := screen.next()
	if again.N != 2 || !again.Fresh {
		t.Fatalf("after Sigma ended its watch the courier sent n %d fresh %v, want a fresh n 2", again.N, again.Fresh)
	}
	screen.ack(again.N)

	server.EndTimeline(conversation, true)
	ended := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == "screen-1" })
	if !strings.Contains(ended.Reason, "timeline ended") {
		t.Errorf("the courier ended with %q, want it to say the timeline ended", ended.Reason)
	}
	if watches := server.TimelineWatches(conversation); watches != 3 {
		t.Errorf("Sigma was asked for %d timeline watches, want 3: the first, one after it ended, and one that ended at once", watches)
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
	return page
}

func rowEntries(rows []chatRow) []int64 {
	var entries []int64
	for _, row := range rows {
		entries = append(entries, row.Entry)
	}
	return entries
}

func TestChatRowsReadsAPageARangeAndAWorkRowOfTheChat(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	for range 3 {
		server.ToolCall(conversation, bashCall("ok"))
	}
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)
	server.ToolCall(conversation, bashCall("a courier deflates this with what it sent before"))
	screen.next()
	entries := screen.entries()
	id := protocol.SessionID(session)

	mark := app.EventCount()
	page := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, Limit: protocol.Ptr(2)})
	if frames := chatRowsFrames(app.Log()[mark:]); frames != 1 {
		t.Errorf("a read came in %d frames, want its page whole in 1", frames)
	}
	if got, want := rowEntries(page.Rows), entries[len(entries)-2:]; !slices.Equal(got, want) || page.Before != entries[len(entries)-3] {
		t.Errorf("a page of 2 read entries %v before %d, want %v before %d", got, page.Before, want, entries[len(entries)-3])
	}
	from, to := int(entries[1]), int(entries[3])
	ranged := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, From: &from, To: &to})
	if got, want := rowEntries(ranged.Rows), entries[1:4]; !slices.Equal(got, want) {
		t.Errorf("the range %d to %d read entries %v, want %v", from, to, got, want)
	}
	work := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, From: &from, To: &to, Work: protocol.Ptr("work-1")})
	if got, want := rowEntries(work.Rows), entries[1:4]; !slices.Equal(got, want) || work.Rows[0].Tag != "call" || work.Rows[0].Work != "work-1" {
		t.Errorf("work row work-1 read %v as %q of %q, want the calls %v it stands for", got, work.Rows[0].Tag, work.Rows[0].Work, want)
	}
}

func TestClosingAChatsSessionEndsItsCourier(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, _, _ := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == "screen-1" })
}

func TestClosingAChatsSessionWhileItsSigmaServerComesBackEndsItsCourier(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, _, server := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.ack(screen.next().N)

	boot := w.HoldNextBoot()
	server.Crash()
	boot.Await()
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	ended := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == "screen-1" })
	boot.Release()
	if !strings.Contains(ended.Reason, "session closed") {
		t.Errorf("the courier ended with %q, want it to say the session closed", ended.Reason)
	}
}

func TestACourierOfAServerThatKeepsNoTimelineEnds(t *testing.T) {
	w := newWorld(t, fakeagent.SampleServer)
	app := w.App()
	session, _, _ := appServerSession(t, w, app, fakeagent.SampleServer)
	watchChat(t, app, session, "screen-1", nil)
	ended := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == "screen-1" })
	if !strings.Contains(ended.Reason, "no timeline") {
		t.Errorf("a courier of a server without a timeline ended with %q, want it to say the harness keeps no timeline", ended.Reason)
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
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	side := createProfile(app, "Side")
	sideApp := w.AppOn(side.ID)
	session, conversation, _ := chatSession(t, w, sideApp)
	watchChat(t, sideApp, session, "side-screen", nil).next()
	server := w.AppServer(fakeagent.Sigma)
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
	if watches := server.TimelineWatches(conversation); watches != 1 {
		t.Errorf("Sigma was asked for %d timeline watches, want only the 1 of the chat's own profile", watches)
	}
	if failure := chatRowsFailure(sideApp, session); failure != "" {
		t.Errorf("chat_rows from the chat's own profile failed: %s", failure)
	}
}

func TestSwitchingProfileEndsTheCouriersOfChatsOutsideItAtOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	home := app.SelectedProfile()
	side := createProfile(app, "Side")
	session, conversation, server := chatSession(t, w, app)
	first := watchChat(t, app, session, "screen-1", nil)
	first.ack(first.next().N)
	second := watchChat(t, app, session, "screen-2", nil)
	second.ack(second.next().N)

	selectProfile(app, home)
	server.ToolCall(conversation, bashCall("still in its profile"))
	first.ack(first.next().N)
	second.ack(second.next().N)

	selectProfile(app, side.ID)
	for _, id := range []string{"screen-1", "screen-2"} {
		if ended := courierEnded(app, id); strings.Contains(ended.Reason, home) {
			t.Errorf("courier %s ended with %q, which names the profile it left", id, ended.Reason)
		}
	}
	server.TimelineUnwatched(conversation)
}

func TestAChatRowsReplyInFlightWhenTheClientLeavesTheChatsProfileIsNotSent(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	side := createProfile(app, "Side")
	session, _, server := chatSession(t, w, app)
	sideSession, _, _ := chatSession(t, w, w.AppOn(side.ID))

	arrived, release := server.HoldNextRows()
	held := "held-read"
	app.Send(protocol.ChatRowsMessage{Cmd: protocol.CmdChatRows, SessionID: protocol.SessionID(session), RequestID: &held})
	arrived()
	selectProfile(app, side.ID)
	release()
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
	w := newWorld(t, fakeagent.Sigma)
	carried := w.PauseAt(pausepoint.ChatWatchCarried)
	app := w.App()
	side := createProfile(app, "Side")
	session, conversation, server := chatSession(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	carried.Await()
	screen.next()

	selectProfile(app, side.ID)
	switched := app.EventCount()
	server.ToolCall(conversation, bashCall("after the switch"))
	server.TimelineCaughtUp(conversation)
	carried.Release()
	courierEnded(app, "screen-1")
	for _, raw := range app.Log()[switched:] {
		var event struct {
			Event   string `json:"event"`
			Courier string
		}
		if json.Unmarshal(raw, &event) == nil && event.Event == testworld.EventCourierFrame && event.Courier == "screen-1" {
			t.Errorf("the client got a courier message of a chat in the profile it left: %s", raw)
		}
	}
	server.TimelineUnwatched(conversation)
}
