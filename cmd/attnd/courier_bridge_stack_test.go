package main_test

import (
	"encoding/json"
	"path/filepath"
	"slices"
	"strconv"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/timeline/timelinetest"
)

type courierRow struct {
	Tag      string `json:"_tag"`
	ID       string `json:"id"`
	Entry    int64  `json:"entry"`
	Approval *struct {
		State    string                 `json:"state"`
		Commands [][]string             `json:"commands"`
		Choices  [][]int                `json:"choices"`
		Rule     *protocol.ApprovalRule `json:"rule"`
	} `json:"approval"`
}

type courierItem struct {
	Tag      string         `json:"_tag"`
	Timeline map[string]any `json:"timeline"`
	Ops      []any          `json:"ops"`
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

type courierScreen struct {
	t        *testing.T
	link     courierLink
	courier  string
	timeline map[string]any
	rows     []courierRow
	state    protocol.ChatState
	n        int
	held     int
	inflater courier.Inflater
}

func watchCourier(t *testing.T, app *testworld.Peer, session, id string, resume *int) *courierScreen {
	t.Helper()
	return watchCourierOver(t, appLink{app}, session, id, resume)
}

func watchCourierOver(t *testing.T, link courierLink, session, id string, resume *int) *courierScreen {
	t.Helper()
	link.watchCourier(session, id, resume)
	return &courierScreen{t: t, link: link, courier: id}
}

func (s *courierScreen) resumeOn(app *testworld.Peer, session string) *courierScreen {
	s.t.Helper()
	return s.resumeOver(appLink{app}, session)
}

func (s *courierScreen) resumeOver(link courierLink, session string) *courierScreen {
	s.t.Helper()
	back := watchCourierOver(s.t, link, session, s.courier, protocol.Ptr(s.n))
	back.timeline, back.rows, back.state, back.n, back.inflater = s.timeline, s.rows, s.state, s.n, s.inflater
	return back
}

func (s *courierScreen) toBudget() {
	s.t.Helper()
	for s.held < courier.SendAhead {
		s.next()
	}
}

func (s *courierScreen) next() protocol.CourierFrame {
	s.t.Helper()
	event := s.link.awaitCourier(s.courier)
	if !event.Fresh && event.N != s.n+1 {
		s.t.Fatalf("courier %s sent message %d after %d", s.courier, event.N, s.n)
	}
	load, err := s.inflater.Inflate(event.Load, event.Fresh)
	if err != nil {
		s.t.Fatalf("courier %s message %d does not inflate: %v", s.courier, event.N, err)
	}
	var items []courierItem
	if err := json.Unmarshal(load, &items); err != nil {
		s.t.Fatalf("courier %s message %d: %v: %s", s.courier, event.N, err, load)
	}
	for _, item := range items {
		switch item.Tag {
		case "timeline":
			s.timeline = item.Timeline
		case "change":
			if err := timelinetest.Apply(s.timeline, item.Ops); err != nil {
				s.t.Fatalf("courier %s message %d does not apply: %v", s.courier, event.N, err)
			}
		}
	}
	raw, err := json.Marshal(s.timeline)
	if err != nil {
		s.t.Fatal(err)
	}
	var shown struct {
		Rows  []courierRow       `json:"rows"`
		State protocol.ChatState `json:"state"`
	}
	if err := json.Unmarshal(raw, &shown); err != nil {
		s.t.Fatalf("courier %s message %d: %v", s.courier, event.N, err)
	}
	s.rows, s.state = shown.Rows, shown.State
	s.n = event.N
	s.held += len(event.Load)
	return event
}

func (s *courierScreen) ack() {
	s.link.ackCourier(s.courier, s.n)
	s.held = 0
}

func (s *courierScreen) requireInOrder() {
	s.t.Helper()
	var entries []int64
	for _, row := range s.rows {
		entries = append(entries, row.Entry)
	}
	if !slices.IsSorted(entries) || len(slices.Compact(slices.Clone(entries))) != len(entries) {
		s.t.Fatalf("courier %s holds rows out of order or twice: entries %v", s.courier, entries)
	}
}

// drawnRows are the rows the desktop draws: the boundary after an answered run is not one of them.
func drawnRows(rows []courierRow) []courierRow {
	return slices.DeleteFunc(slices.Clone(rows), func(r courierRow) bool { return r.Tag == "turn" })
}

func requireChatRows(t *testing.T, app *testworld.Peer, session string, want []courierRow) {
	t.Helper()
	raw, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)})
	if failure != "" {
		t.Fatalf("chat_rows for the chat on the outpost failed: %s", failure)
	}
	var page struct {
		Rows []courierRow `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		t.Fatalf("chat_rows page: %v: %s", err, raw)
	}
	if got, want := drawnRows(page.Rows), drawnRows(want); !slices.Equal(got, want) {
		t.Fatalf("chat_rows read the chat as %v, want the rows its courier sent, %v", got, want)
	}
}

func chatTurnOn(t *testing.T, pair *testworld.OutpostPair, settled protocol.Session, request, words string) protocol.Session {
	t.Helper()
	sendToChat(t, pair.App, string(settled.ID), request, words)
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; got != words {
		t.Fatalf("the outpost's agent took %q, want the words sent", got)
	}
	return testworld.AwaitStateAfter(pair.App, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

func TestAChatOnAnOutpostCrossesTheBridgeByCourierBesideATerminal(t *testing.T) {
	t.Parallel()
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) { p.Outpost.Vars = append(p.Outpost.Vars, "SHELL=/bin/bash") })
	app := pair.App
	onOutpost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
	session := pair.Home.Spawn(app, fakeagent.Codex, pair.Outpost.Path("chat"), onOutpost, inChat)
	settled := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	shell := pair.Home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), pair.Outpost.Path("shell"), onOutpost)
	if hosts, _ := filepath.Glob(filepath.Join(pair.Home.Dir, "harness-hosts", "*")); len(hosts) != 0 {
		t.Fatalf("the home started harness hosts %v for a chat on the outpost", hosts)
	}

	screen := watchCourier(t, app, session, "screen-1", nil)
	if first := screen.next(); first.N != 1 || !first.Fresh {
		t.Fatalf("the first message from the outpost was n %d fresh %v, want a fresh n 1", first.N, first.Fresh)
	}
	screen.ack()
	opened := len(screen.rows)
	settled = chatTurnOn(t, pair, settled, "words-1", "hello")
	screen.awaitRows(countTag("assistant", 1))
	t.Logf("(1) the home's app got the outpost's chat fresh at n 1, then %d rows in order by n %d", len(screen.rows)-opened, screen.n)

	slow := watchCourier(t, pair.Home.App(), session, "slow-screen", nil)
	slow.next()
	const turns = 4
	for i := range turns {
		settled = chatTurnOn(t, pair, settled, "big-"+strconv.Itoa(i), testworld.Incompressible(uint64(i), 9000))
	}
	app.TypeLine(shell, "seq 1 20000 | tail -n 1; echo beside-$((20+22))")
	screen.awaitRows(countTag("assistant", 1+turns))
	app.AwaitScreen(shell, "beside-42")
	slow.toBudget()
	if len(slow.rows) >= len(screen.rows) {
		t.Fatalf("the screen that applies nothing holds n %d and %d rows while the other screen holds %d rows; want it held behind the other", slow.n, len(slow.rows), len(screen.rows))
	}
	t.Logf("(2) a screen that applies nothing stopped at n %d holding %d unacknowledged bytes, while the other screen got all %d rows and a terminal on the same bridge printed 20000 lines", slow.n, slow.held, len(screen.rows))

	slow.ack()
	if caughtUp := slow.next(); caughtUp.Fresh || len(drawnRows(slow.rows)) != len(drawnRows(screen.rows)) {
		t.Fatalf("after its acknowledgement the slow screen got n %d fresh %v holding %d rows, want one change bringing all %d rows", caughtUp.N, caughtUp.Fresh, len(slow.rows), len(screen.rows))
	}
	slow.requireInOrder()
	t.Logf("(3) its acknowledgement crossed the bridge to the owner, which caught it up to %d rows by n %d", len(slow.rows), slow.n)

	local := pair.Home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), pair.Home.Path("local"))
	resume := pair.SSH.Pause(pair.Destination)
	pair.Home.Advance(bridge.StallAfter)
	outpostState(app, "outpost", protocol.OutpostStateStalled)
	stalled := watchCourier(t, app, session, "stalled-screen", nil)
	app.TypeLine(local, "echo typed-while-stalled-$((3+4))")
	app.AwaitScreen(local, "typed-while-stalled-7")
	resume()
	if first := stalled.next(); first.N != 1 || !first.Fresh {
		t.Fatalf("the watch sent while the bridge stalled got n %d fresh %v once it recovered, want a fresh n 1", first.N, first.Fresh)
	}
	t.Log("(3b) a watch sent while the bridge stalled left the app's typing to a home terminal untouched, and opened once the bridge recovered")

	gated, release := acpGate(t)
	sendToChat(t, app, session, "gated", gated)
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; got != gated {
		t.Fatalf("the outpost's agent took %q, want %q", got, gated)
	}
	screen.awaitRows(countTag("call", 1))
	pair.Disconnect()
	lost := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == screen.courier })
	mark := app.EventCount()
	watchCourier(t, app, session, screen.courier, protocol.Ptr(screen.n))
	unrouted := testworld.AwaitSince(app, mark, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == screen.courier })
	release()
	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	returned := outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	for _, ended := range []protocol.CourierEndedEvent{lost, unrouted} {
		if away := protocol.Deref(ended.Outpost); away != returned.ID {
			t.Fatalf("the home ended the courier with %q naming outpost %q, want %q, the outpost whose return lets the app watch again", ended.Reason, away, returned.ID)
		}
	}
	t.Logf("(4a) the bridge's drop ended the courier with %q, and a watch while the outpost was away with %q; both named outpost %s, which outposts_updated then showed reachable", lost.Reason, unrouted.Reason, returned.ID)
	watchCourier(t, app, shell, "shell-screen", nil)
	refused := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == "shell-screen" })
	if refused.Outpost != nil {
		t.Fatalf("the reachable outpost refused a watch on a session with no chat (%q) and the end named outpost %q, want an end the app keeps ended", refused.Reason, *refused.Outpost)
	}
	t.Logf("(4b) the reachable outpost refused a watch on a shell session with %q, an end that names no outpost", refused.Reason)
	back := screen.resumeOn(app, session)
	if gap := back.next(); gap.N != screen.n+1 || gap.Fresh {
		t.Fatalf("after the bridge returned the courier sent n %d fresh %v, want only the gap from n %d", gap.N, gap.Fresh, screen.n+1)
	}
	back.ack()
	back.awaitRows(countTag("assistant", 3+turns))
	t.Logf("(4) after the bridge dropped and returned, the watch resumed from n %d with only the gap, which ran on to the end of the turn let go while the bridge was down", screen.n)

	requireChatRows(t, app, session, back.rows)
	t.Log("(5) chat_rows reached the outpost's chat and answered the rows its courier sent")
}
