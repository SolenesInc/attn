package main_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type courierRow struct {
	Entry int64 `json:"entry"`
}

type courierItem struct {
	Tag      string `json:"_tag"`
	Timeline struct {
		Rows []courierRow `json:"rows"`
	} `json:"timeline"`
	Ops []json.RawMessage `json:"ops"`
}

type courierScreen struct {
	t       *testing.T
	app     *testworld.Peer
	courier string
	rows    []courierRow
	n       int
	held    int
}

func watchCourier(t *testing.T, app *testworld.Peer, session, id string, resume *int) *courierScreen {
	t.Helper()
	app.Send(protocol.ChatWatchMessage{Cmd: protocol.CmdChatWatch, SessionID: protocol.SessionID(session), Courier: id, Resume: resume})
	return &courierScreen{t: t, app: app, courier: id}
}

func (s *courierScreen) resumeOn(app *testworld.Peer, session string) *courierScreen {
	s.t.Helper()
	back := watchCourier(s.t, app, session, s.courier, protocol.Ptr(s.n))
	back.rows, back.n = slices.Clone(s.rows), s.n
	return back
}

func (s *courierScreen) toBudget() {
	s.t.Helper()
	for s.held < courier.SendAhead {
		s.next()
	}
}

func (s *courierScreen) next() protocol.CourierEvent {
	s.t.Helper()
	event := testworld.Await(s.app, protocol.EventCourier, func(e protocol.CourierEvent) bool { return e.Courier == s.courier })
	if !protocol.Deref(event.Fresh) && event.N != s.n+1 {
		s.t.Fatalf("courier %s sent message %d after %d", s.courier, event.N, s.n)
	}
	var items []courierItem
	if err := json.Unmarshal(event.Load, &items); err != nil {
		s.t.Fatalf("courier %s message %d: %v: %s", s.courier, event.N, err, event.Load)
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
				var inserted []courierRow
				if err := json.Unmarshal(op[4], &inserted); err != nil {
					s.t.Fatalf("splice in courier %s message %d: %v", s.courier, event.N, err)
				}
				s.rows = append(s.rows, inserted...)
			}
		}
	}
	s.n = event.N
	s.held += len(event.Load)
	return event
}

func (s *courierScreen) ack() {
	s.app.Send(protocol.CourierAckMessage{Cmd: protocol.CmdCourierAck, Courier: s.courier, Applied: s.n})
	s.held = 0
}

func (s *courierScreen) until(rows int) {
	s.t.Helper()
	for len(s.rows) < rows {
		s.next()
		s.ack()
	}
	s.requireInOrder()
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

func courierBash(output string) fakeagent.ServerToolCall {
	return fakeagent.ServerToolCall{Name: "bash", Input: map[string]any{"command": "make test"}, Output: output}
}

func spawnSigmaOn(t *testing.T, home, owner *testworld.Stack, app *testworld.Peer, machine string) (string, *fakeagent.AppServer) {
	t.Helper()
	id := home.Spawn(app, fakeagent.Sigma, owner.Path("chat"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(machine) })
	server := owner.AppServer(fakeagent.Sigma)
	server.Started(id)
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return id, server
}

func requireChatRows(t *testing.T, app *testworld.Peer, session string, want []courierRow) {
	t.Helper()
	request := fmt.Sprintf("rows-%d", app.EventCount())
	result := testworld.Request(app, protocol.ChatRowsMessage{Cmd: protocol.CmdChatRows, SessionID: protocol.SessionID(session), Limit: protocol.Ptr(2), RequestID: &request},
		protocol.EventChatRowsResult, func(r protocol.ChatRowsResultMessage) bool { return protocol.Deref(r.RequestID) == request })
	if !result.Success {
		t.Fatalf("chat_rows for the chat on the outpost failed: %s", protocol.Deref(result.Error))
	}
	var page struct {
		Rows []courierRow `json:"rows"`
	}
	if err := json.Unmarshal(result.Page, &page); err != nil {
		t.Fatalf("chat_rows page: %v: %s", err, result.Page)
	}
	if !slices.Equal(page.Rows, want[len(want)-2:]) {
		t.Fatalf("chat_rows read the last two rows as %v, want %v", page.Rows, want[len(want)-2:])
	}
}

func TestAChatOnAnOutpostCrossesTheBridgeByCourierBesideATerminal(t *testing.T) {
	pair := sigmaOutpostPair(t, func(p *testworld.OutpostPair) { p.Outpost.Vars = append(p.Outpost.Vars, "SHELL=/bin/bash") })
	app := pair.App
	session, server := spawnSigmaOn(t, pair.Home, pair.Outpost, app, pair.Host)
	conversation := session
	shell := pair.Home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), pair.Outpost.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	requireNoHomeSigmaServer(t, pair)

	screen := watchCourier(t, app, session, "screen-1", nil)
	if first := screen.next(); first.N != 1 || !protocol.Deref(first.Fresh) {
		t.Fatalf("the first message from the outpost was n %d fresh %v, want a fresh n 1", first.N, protocol.Deref(first.Fresh))
	}
	screen.ack()
	opened := len(screen.rows)
	for range 3 {
		server.ToolCall(conversation, courierBash("ok"))
	}
	screen.until(opened + 6)
	t.Logf("(1) the home's app got the outpost's chat fresh at n 1, then %d rows in order by n %d", len(screen.rows)-opened, screen.n)

	slow := watchCourier(t, pair.Home.App(), session, "slow-screen", nil)
	slow.next()
	const calls = 40
	for range calls {
		server.ToolCall(conversation, courierBash(strings.Repeat("all 412 tests passed\n", 80)))
	}
	app.TypeLine(shell, "seq 1 20000 | tail -n 1; echo beside-$((20+22))")
	screen.until(opened + 6 + 2*calls)
	app.AwaitScreen(shell, "beside-42")
	slow.toBudget()
	if sent := server.TimelineHeld(conversation); slow.n != sent || len(slow.rows) >= len(screen.rows) {
		t.Fatalf("the screen that applies nothing holds n %d and %d rows while its Sigma watch sent %d items and the other screen holds %d rows; want it held at what Sigma sent, behind the other", slow.n, len(slow.rows), sent, len(screen.rows))
	}
	t.Logf("(2) a screen that applies nothing stopped at n %d holding %d unacknowledged bytes, with its Sigma watch held, while the other screen got all %d rows and a terminal on the same bridge printed 20000 lines", slow.n, slow.held, len(screen.rows))

	slow.ack()
	for len(slow.rows) < len(screen.rows) {
		slow.next()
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
	if first := stalled.next(); first.N != 1 || !protocol.Deref(first.Fresh) {
		t.Fatalf("the watch sent while the bridge stalled got n %d fresh %v once it recovered, want a fresh n 1", first.N, protocol.Deref(first.Fresh))
	}
	t.Log("(3b) a watch sent while the bridge stalled left the app's typing to a home terminal untouched, and opened once the bridge recovered")

	pair.Disconnect()
	lost := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == screen.courier })
	mark := app.EventCount()
	watchCourier(t, app, session, screen.courier, protocol.Ptr(screen.n))
	unrouted := testworld.AwaitSince(app, mark, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == screen.courier })
	server.ToolCall(conversation, courierBash("missed while the bridge was down"))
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
	gap := back.next()
	if gap.N != screen.n+1 || protocol.Deref(gap.Fresh) || len(back.rows) != len(screen.rows)+2 {
		t.Fatalf("after the bridge returned the courier sent n %d fresh %v and left %d rows, want only the gap: n %d with the 2 rows missed", gap.N, protocol.Deref(gap.Fresh), len(back.rows), screen.n+1)
	}
	back.ack()
	back.requireInOrder()
	t.Logf("(4) after the bridge dropped and returned, the watch resumed from n %d with only the gap (n %d, 2 rows)", screen.n, gap.N)

	requireChatRows(t, app, session, back.rows)
	t.Log("(5) chat_rows reached the outpost's Sigma server and answered the last two rows")
}

func TestAChatOnTheMachineThatDialsItsHomeReachesTheAppItRelays(t *testing.T) {
	w := newReverseWorld(t, testworld.WithAgents(fakeagent.Sigma))
	row := w.join()
	awaitMachineNotebook(t, w.app, row.ID, protocol.OutpostNotebookStateInSync)
	requireStdout(t, w.home.Attn("settings", "set", "sigma_enabled", "true"), "true")
	awaitAgentAvailable(w.laptop.MachineApp(), fakeagent.Sigma)
	session, server := spawnSigmaOn(t, w.home, w.laptop, w.app, row.ID)
	conversation := session
	if servers := w.home.AppServers(fakeagent.Sigma); servers != 0 {
		t.Fatalf("the home started %d Sigma servers for a chat on the laptop, want none", servers)
	}

	relayed := w.laptop.TrustedApp()
	screen := watchCourier(t, relayed, session, "laptop-screen", nil)
	if first := screen.next(); first.N != 1 || !protocol.Deref(first.Fresh) {
		t.Fatalf("the relayed app's first message was n %d fresh %v, want a fresh n 1", first.N, protocol.Deref(first.Fresh))
	}
	screen.ack()
	opened := len(screen.rows)
	const calls = 40
	for range calls {
		server.ToolCall(conversation, courierBash(strings.Repeat("all 412 tests passed\n", 80)))
	}
	screen.toBudget()
	sent := server.TimelineHeld(conversation)
	if screen.n != sent {
		t.Fatalf("with nothing acknowledged the relayed app holds n %d while the laptop's Sigma watch sent %d items, want it held at what Sigma sent", screen.n, sent)
	}
	screen.ack()
	screen.until(opened + 2*calls)
	t.Logf("(1) the app the laptop relays to its home got the laptop's chat through the home in order, n 1 to %d; the owner held Sigma at %d items until the app's acknowledgement reached it", screen.n, sent)

	relayed.Close()
	server.ToolCall(conversation, courierBash("missed while the app was away"))
	back := screen.resumeOn(w.laptop.TrustedApp(), session)
	if gap := back.next(); gap.N != screen.n+1 || protocol.Deref(gap.Fresh) || len(back.rows) != len(screen.rows)+2 {
		t.Fatalf("the relayed app that came back got n %d fresh %v and %d rows, want only the gap: n %d with the 2 rows missed", gap.N, protocol.Deref(gap.Fresh), len(back.rows), screen.n+1)
	}
	back.requireInOrder()
	requireChatRows(t, back.app, session, back.rows)
	t.Log("(2) the relayed app came back with its courier and number and got only the gap; chat_rows reached the laptop and answered")
}

func TestAClientThatSwitchesProfileWhileACourierOpensOverTheBridgeGetsNothingMoreOfThatChat(t *testing.T) {
	var carried *testworld.Pause
	pair := sigmaOutpostPair(t, func(p *testworld.OutpostPair) { carried = p.Home.PauseAt(pausepoint.ChatWatchCarried) })
	app := pair.App
	session, server := spawnSigmaOn(t, pair.Home, pair.Outpost, app, pair.Host)
	conversation := session
	side := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	screen := watchCourier(t, app, session, "screen-1", nil)
	carried.Await()
	screen.next()

	testworld.Request(app, protocol.ProfileSelectMessage{Cmd: protocol.CmdProfileSelect, RequestID: "select-side", ProfileID: side.Profile.ID}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "select-side" })
	switched := app.EventCount()
	server.ToolCall(conversation, courierBash("after the switch"))
	server.TimelineCaughtUp(conversation)
	carried.Release()
	testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == screen.courier })
	for _, raw := range app.Log()[switched:] {
		var event protocol.CourierEvent
		if json.Unmarshal(raw, &event) == nil && event.Event == protocol.EventCourier && event.Courier == screen.courier {
			t.Errorf("the client got a courier message of a chat in the profile it left: %s", raw)
		}
	}
	server.TimelineUnwatched(conversation)
}
