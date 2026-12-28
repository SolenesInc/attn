package main_test

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func settleAnswered(app *testworld.Peer, session protocol.SessionID) {
	app.T.Helper()
	answer := testworld.Request(app, protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: session, RequestID: protocol.Ptr("settle")},
		protocol.EventCommandOutcome, func(e protocol.CommandOutcomeEvent) bool { return e.RequestID == "settle" })
	if answer.Outcome != protocol.CommandOutcomeOk {
		app.T.Fatalf("settling the turn of session %s = %+v, want ok", session, answer)
	}
}

func TestTheSupervisorOpensTheTurnOfAnOutpostAgentThatStoppedQuietly(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	home.Vars = append(home.Vars, "ATTN_HEADLESS_TASKS=on")
	home.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, "Decide whether this agent's turn should open to the user now."):
			task.Answer(`{"verdict":"OPEN","label":"unread report","reason":"the fix landed and only this session reports it"}`)
		case task.JudgesATurn():
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Refund flow")
		}
	})
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	home.Start()
	outpost.Start()
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	requireStdout(t, home.Attn("settings", "set", "queue_mode_enabled", "true"), "true")

	session := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	run := outpost.LaunchedCarrying(app.Terminal(session))
	app.TypeLine(session, "plan the refund flow")
	run.Prompted()
	planning := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("Planned the refund flow. <!-- attn:state=idle -->")
	owed := testworld.AwaitStateAfter(app, planning, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	})
	app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: owed.ID})
	settled := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.StateSince == owed.StateSince && !protocol.Deref(s.TurnOwed)
	})

	sender := home.Spawn(app, fakeagent.Harness("shell"), home.Path("sender"))
	if _, err := home.Client().AgentMsg(session, protocol.SessionID(sender), "the review is in"); err != nil {
		t.Fatal(err)
	}
	outpost.Advance(sessionmonitor.QuietWindow)
	run.Prompted()
	working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
	stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the notification run's stop opened a turn: %+v", stopped)
	}

	home.AwaitTimer(daemon.AttentionStopTimer)
	home.FirePending(daemon.AttentionStopTimer)
	surfaced := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	if got := surfaced.Attention; got.Verdict != "open" || protocol.Deref(got.Label) != "unread report" || got.Reason != "the fix landed and only this session reports it" {
		t.Errorf("the outpost agent's turn carries %+v, want the open verdict and its reason", got)
	}
	text := home.Attn("state", "explain", session).Stdout
	if !strings.Contains(text, "latest verdict: open (unread report) by headless/claude-sonnet-fake") || !strings.Contains(text, "supervisor") {
		t.Errorf("state explain does not print the verdict and the surface:\n%s", text)
	}
}

func TestTheSupervisorSurfacesAnOutpostAgentAfterRestartOnceTheOutpostReconnects(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	home.Vars = append(home.Vars, "ATTN_HEADLESS_TASKS=on")
	home.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case task.JudgesATurn():
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Refund flow")
		}
	})
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	home.Start()
	outpost.Start()
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	requireStdout(t, home.Attn("settings", "set", "queue_mode_enabled", "true"), "true")

	session := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	run := outpost.LaunchedCarrying(app.Terminal(session))
	app.TypeLine(session, "plan the refund flow")
	run.Prompted()
	planning := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("Planned the refund flow. <!-- attn:state=idle -->")
	owed := testworld.AwaitStateAfter(app, planning, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	})
	app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: owed.ID})
	settled := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.StateSince == owed.StateSince && !protocol.Deref(s.TurnOwed)
	})

	sender := home.Spawn(app, fakeagent.Harness("shell"), home.Path("sender"))
	if _, err := home.Client().AgentMsg(session, protocol.SessionID(sender), "the review is in"); err != nil {
		t.Fatal(err)
	}
	outpost.Advance(sessionmonitor.QuietWindow)
	run.Prompted()
	working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if _, err := home.Client().AgentInboxBatch(protocol.SessionID(session), 0); err != nil {
		t.Fatal(err)
	}
	if _, err := home.Client().AskOpen(protocol.SessionID(session), "", ":::question\nLand the fix?\n- [ ] Yes\n- [ ] No\n:::\n", "Land the fix?", outpost.Path("shop")); err != nil {
		t.Fatal(err)
	}
	run.Reply("All tests pass; waiting on your answer in the ask queue. <!-- attn:state=idle -->")
	stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the notification run's stop opened a turn: %+v", stopped)
	}
	home.AwaitTimer(daemon.AttentionStopTimer)

	home.Stop()
	pair.Disconnect()
	outpost.Stop()
	home.Advance(16 * time.Minute)
	home.Start()
	homeApp := home.App()
	home.AwaitJobsSettled()

	if dbg := home.Attn("debug", "attention", "--session", session); dbg.Code == 0 && strings.TrimSpace(dbg.Stdout) != "" {
		t.Fatalf("the home judged the outpost agent while its outpost was offline:\n%s", dbg.Stdout)
	} else if dbg.Code != 0 && !strings.Contains(dbg.Stderr, "no such file:") {
		t.Fatalf("debug attention failed unexpectedly: code=%d stderr=%q", dbg.Code, dbg.Stderr)
	}

	outpost.Start()
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	defer stopRetries()
	surfaced := testworld.AwaitSession(homeApp, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	if got := surfaced.Attention; got.Verdict != "open" || got.Decider != "rule:ask_open" || protocol.Deref(got.Label) != "asks you" {
		t.Errorf("once the outpost reconnected the turn carried %+v, want open (asks you) by rule:ask_open", got)
	}
	text := home.Attn("state", "explain", session).Stdout
	if !strings.Contains(text, "latest verdict: open (asks you) by rule:ask_open") || !strings.Contains(text, "supervisor") {
		t.Errorf("state explain does not print the verdict and the surface:\n%s", text)
	}

	settleAnswered(homeApp, surfaced.ID)
	testworld.AwaitSession(homeApp, session, func(s protocol.Session) bool { return !protocol.Deref(s.TurnOwed) })
	judged := func() string {
		log := strings.Split(home.Attn("debug", "attention", "--session", session).Stdout, "\n")
		return strings.Join(slices.DeleteFunc(log, func(line string) bool { return strings.Contains(line, " follow-up ") }), "\n")
	}
	beforeReconnect := judged()

	lostMark := homeApp.EventCount()
	pair.Disconnect()
	outpost.Stop()
	testworld.AwaitSince(homeApp, lostMark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, o := range m.Outposts {
			if o.ID == pair.Host && o.State != protocol.OutpostStateConnected {
				return true
			}
		}
		return false
	})
	connectedMark := homeApp.EventCount()
	outpost.Start()
	pair.Reconnect()
	testworld.AwaitSince(homeApp, connectedMark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, o := range m.Outposts {
			if o.ID == pair.Host && o.State == protocol.OutpostStateConnected {
				return true
			}
		}
		return false
	})
	home.AwaitJobsSettled()

	if after := home.Attn("state", "explain", session).Stdout; !strings.Contains(after, "latest verdict: open (asks you) by rule:ask_open") {
		t.Errorf("state explain lost verdict after reconnect:\n%s", after)
	}
	if got := judged(); got != beforeReconnect {
		t.Errorf("reconnecting after settle re-judged the settled stop:\nbefore:\n%s\nafter:\n%s", beforeReconnect, got)
	}
	sessions, err := home.Client().Query("")
	if err != nil {
		t.Fatal(err)
	}
	for _, s := range sessions {
		if string(s.ID) == session && protocol.Deref(s.TurnOwed) {
			t.Errorf("reconnecting the outpost reopened the turn the user settled: %+v", s)
		}
	}
}
