package daemon_test

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAClosedSessionLeavesEveryLiveViewAndKeepsItsFirstClose(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	live := w.Spawn(app, fakeagent.Claude, w.Path("live"))
	gone := w.Spawn(app, fakeagent.Claude, w.Path("gone"))
	w.Launched(live)
	w.Launched(gone)

	closeSession(t, cli, gone, "work finished")
	closed := awaitClosed(app, gone)
	if protocol.Deref(closed.ClosedBy) != gone || protocol.Deref(closed.CloseReason) != "work finished" {
		t.Errorf("closed row = %+v, want %s closing itself because the work finished", closed, gone)
	}
	if err := cli.Unregister(protocol.SessionID(gone)); err != nil {
		t.Fatalf("a second close: %v", err)
	}
	if again := showSession(t, cli, gone); protocol.Deref(again.ClosedBy) != gone || protocol.Deref(again.CloseReason) != "work finished" ||
		protocol.Deref(again.ClosedAt) != protocol.Deref(closed.ClosedAt) {
		t.Errorf("after a second close the row = %+v, want the first close kept", again)
	}
	if err := w.InjectSession(gone, "gone", w.Path("gone"), "claude"); err == nil {
		t.Error("registering over the closed session was accepted")
	}
	if ids := queriedIDs(t, cli, ""); !slices.Equal(ids, []string{live}) {
		t.Errorf("query = %v, want only the live session %s", ids, live)
	}

	w.restart()
	if got := ledgerIDs(ledger(t, w.Client(), client.SessionListOptions{Closed: true})); !slices.Equal(got, []string{gone}) {
		t.Errorf("closed ledger after a restart = %v, want the closed row", got)
	}
}

func TestAClosedSessionNamesWhoClosedIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	fromApp := w.Spawn(app, fakeagent.Claude, w.Path("app"))
	fromTerminal := w.Spawn(app, fakeagent.Claude, w.Path("terminal"))
	fromAgent := w.Spawn(app, fakeagent.Claude, w.Path("agent"))
	closer := w.Spawn(app, fakeagent.Claude, w.Path("closer"))
	cleared := w.Spawn(app, fakeagent.Claude, w.Path("cleared"))
	for _, id := range []string{fromApp, fromTerminal, fromAgent, closer} {
		w.Launched(id)
	}
	claude := w.Launched(cleared)

	if closed := closeFromApp(app, fromApp); !closed.Accepted {
		t.Fatalf("the app closes %s: %s", fromApp, protocol.Deref(closed.Error))
	}
	if err := cli.Unregister(protocol.SessionID(fromTerminal)); err != nil {
		t.Fatalf("a plain terminal closes %s: %v", fromTerminal, err)
	}
	if err := cli.WithCaller(protocol.TerminalID(app.Terminal(closer))).Unregister(protocol.SessionID(fromAgent)); err != nil {
		t.Fatalf("%s closes %s from its terminal: %v", closer, fromAgent, err)
	}
	clearClaude(app, claude, cleared)

	for id, want := range map[string]string{fromApp: "user", fromTerminal: "user", fromAgent: closer, cleared: "attn"} {
		if by := protocol.Deref(awaitClosed(app, id).ClosedBy); by != want {
			t.Errorf("%s was closed by %q, want %q", id, by, want)
		}
		if by := protocol.Deref(showSession(t, cli, id).ClosedBy); by != want {
			t.Errorf("session show %s says closed by %q, want %q", id, by, want)
		}
	}
}

func TestALateReportCannotRewriteAClosedSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	session := w.Spawn(app, fakeagent.Claude, w.Path("brief"))
	run := w.Launched(session)
	terminal := protocol.TerminalID(app.Terminal(session))
	app.TypeLine(session, "write the brief")
	run.Prompted()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	closeSession(t, cli, session, "brief delivered")
	atClose := showSession(t, cli, session)

	_ = cli.UpdateState(terminal, protocol.StateWaitingInput)
	_ = cli.UpdateStateFromHookEvidence(terminal, protocol.StateWaitingInput, "", "Stop", "")
	_ = cli.RenameSession(protocol.SessionID(session), "renamed after the close")

	after := showSession(t, cli, session)
	if after.State != atClose.State || after.LastSeen != atClose.LastSeen || after.Label != atClose.Label ||
		after.ProfileID != atClose.ProfileID || after.Directory != atClose.Directory {
		t.Errorf("closed row after late reports:\n got=%+v\nwant=%+v", after, atClose)
	}
	if ids := queriedIDs(t, cli, ""); len(ids) != 0 {
		t.Errorf("query = %v, want no live session after the close", ids)
	}
}

func TestAReopenedSessionComesBackWithItsDraftPullRequestsCostAndLaunchButNoOldTurn(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()

	kept := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Model = protocol.Ptr("claude-sonnet-fake")
		m.Effort = protocol.Ptr("high")
		m.YoloMode = protocol.Ptr(true)
	})
	first := w.Launched(kept)
	keptTerminal := protocol.TerminalID(app.Terminal(kept))
	app.TypeLine(kept, "price the cart")
	first.Prompted()
	question := "Which currency? <!-- attn:state=waiting_input -->"
	first.Reply(question)
	owing := testworld.AwaitSession(app, kept, func(s protocol.Session) bool {
		return protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens == claudeTokens(question)
	})
	spent := owing.Usage.TotalTokens
	if saved := keepDraft(app, annotationsDraft(kept, 1, []protocol.SessionAnnotation{}, "the tax is wrong")); !saved.Success {
		t.Fatalf("save annotation draft: %s", protocol.Deref(saved.Error))
	}
	if err := cli.RecordPullRequestCreated(protocol.SessionID(kept), "https://github.com/acme/shop/pull/7"); err != nil {
		t.Fatalf("record pull request: %v", err)
	}
	testworld.AwaitSession(app, kept, func(s protocol.Session) bool { return len(s.PullRequests) == 1 })

	dropped := w.Spawn(app, fakeagent.Claude, w.Path("blog"))
	other := w.Launched(dropped)
	app.TypeLine(dropped, "draft a post")
	other.Prompted()
	other.Reply("Drafted. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, dropped, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	closeSession(t, cli, kept, "priced")
	closeSession(t, cli, dropped, "drafted")
	awaitClosed(app, kept)
	awaitClosed(app, dropped)
	_ = cli.UpdateState(keptTerminal, protocol.StateWorking)
	_ = cli.UpdateStateFromHookEvidence(keptTerminal, protocol.StateIdle, "", "Stop", "")

	w.restart()
	app = w.App()
	cli = w.Client()
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(kept)}); err != nil {
		t.Fatalf("reopen: %v", err)
	}
	resumed := w.Launched(kept)
	if closedAt := protocol.Deref(showSession(t, cli, kept).ClosedAt); closedAt != "" {
		t.Errorf("the reopened session's row still reads closed at %s", closedAt)
	}
	model, _ := flagValue(resumed.Argv, "--model")
	effort, _ := flagValue(resumed.Argv, "--effort")
	if !resumed.Resumed || resumed.ConversationID != first.ConversationID || model != "claude-sonnet-fake" || effort != "high" ||
		!slices.Contains(resumed.Argv, "--dangerously-skip-permissions") {
		t.Fatalf("reopen ran claude %q, want -r %s on claude-sonnet-fake at high effort skipping permissions", resumed.Argv, first.ConversationID)
	}
	back := queriedSession(t, cli, kept)
	if protocol.Deref(back.TurnOwed) && protocol.Deref(back.TurnOpenedAt) == protocol.Deref(owing.TurnOpenedAt) {
		t.Errorf("reopened session still owes the turn opened at %q before its close; a closed session owes no turn", protocol.Deref(owing.TurnOpenedAt))
	}
	if back.Usage == nil || back.Usage.TotalTokens != spent || len(back.PullRequests) != 1 {
		t.Errorf("reopened session usage %+v with %d pull requests, want the %d tokens and one pull request it had before the close",
			back.Usage, len(back.PullRequests), spent)
	}
	if draft := draftOf(w.App().Initial.Drafts, protocol.DraftKindAnnotations, kept); draft == nil || protocol.Deref(draft.Annotations.Note) != "the tax is wrong" {
		t.Errorf("annotation draft after the reopen = %+v, want the one saved before the close", draft)
	}

	app.TypeLine(kept, "add shipping")
	resumed.Prompted()
	reply := "Shipping added. <!-- attn:state=idle -->"
	resumed.Reply(reply)
	awaitUsageTokens(app, kept, spent+claudeTokens(reply))

	w.restartHoldingRevives()
	app = w.App()
	states := map[string]protocol.SessionState{}
	for _, s := range app.Initial.Sessions {
		states[string(s.ID)] = s.State
	}
	if states[kept] != protocol.SessionStateRecoverable {
		t.Errorf("the reopened session came back %q after a restart, want recoverable", states[kept])
	}
	if _, ok := states[dropped]; ok {
		t.Error("the session left closed came back after a restart")
	}
}

func closeSession(t *testing.T, cli *client.Client, id, reason string) {
	t.Helper()
	if _, err := cli.AgentClose(id, protocol.SessionID(id), reason); err != nil {
		t.Fatalf("%s closes itself: %v", id, err)
	}
}

func awaitClosed(app *testworld.Peer, id string) protocol.SessionLedgerEntry {
	app.T.Helper()
	closed := testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == id
	})
	return *closed.SessionLedgerEntry
}

func showSession(t *testing.T, cli *client.Client, id string) protocol.SessionLedgerEntry {
	t.Helper()
	shown, err := cli.SessionShow(protocol.SessionID(id))
	if err != nil {
		t.Fatalf("session show %s: %v", id, err)
	}
	return shown.Entry
}

func queriedIDs(t *testing.T, cli *client.Client, filter string) []string {
	t.Helper()
	sessions, err := cli.Query(filter)
	if err != nil {
		t.Fatalf("query %q: %v", filter, err)
	}
	ids := make([]string, 0, len(sessions))
	for _, s := range sessions {
		ids = append(ids, string(s.ID))
	}
	return ids
}
