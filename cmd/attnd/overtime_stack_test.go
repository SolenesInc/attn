package main_test

import (
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	overtimeReceipt = "takes the message at its next step, because its run is in overtime"
	doorbellLine    = "unread items in your attn inbox"
)

func messaged(t *testing.T, s *testworld.Stack, from, to, text string) protocol.AgentMsgResult {
	t.Helper()
	ran := s.Run(testworld.Invocation{Args: []string{"agent", "msg", to, text, "--json"}, Session: from})
	if ran.Code != 0 {
		t.Fatalf("attn agent msg from %s to %s exited %d: %s", from, to, ran.Code, ran.Stderr)
	}
	var sent protocol.AgentMsgResult
	ran.JSON(t, &sent)
	return sent
}

func explainsOvertime(t *testing.T, s *testworld.Stack, session string) bool {
	t.Helper()
	var explained protocol.StateExplainResult
	s.Attn("state", "explain", session, "--json").JSON(t, &explained)
	return slices.ContainsFunc(explained.Observations, func(o protocol.StateExplainEntry) bool {
		return o.Source == "run" && o.Claim == "overtime" && protocol.Deref(o.Cause) == sessionmonitor.OvertimeRanLong
	})
}

func endedIdle(app *testworld.Peer, session string, codex *fakeagent.Run) {
	codex.Reply("Read it. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
}

func TestADaemonRestartDropsOvertimeAndTheRunCountsItsTwentyMinutesAgain(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.Start()
	app := s.App()
	const lead = "lead-1111-2222"
	register(t, s, lead, "lead")
	session := s.Spawn(app, fakeagent.Codex, s.Path("shop"))
	codex := s.Launched(session)
	app.TypeLine(session, "find the flaky checkout test")
	codex.Prompted()
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
	codex.ProgramStatus("state=working:app=codex")
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return protocol.Deref(x.StateReason) == "program_working" })
	s.AwaitArmed(sessionmonitor.OvertimeTimer)
	s.Advance(sessionmonitor.OvertimeAfter)

	if sent := messaged(t, s, lead, session, "rebase onto main"); sent.Status != protocol.AgentMsgStatusNotified || !strings.Contains(sent.Detail, overtimeReceipt) {
		t.Fatalf("a message to a run in overtime = %+v, want notified with %q", sent, overtimeReceipt)
	}
	if got := s.CodexServer().Prompted(codex.ConversationID); !strings.Contains(got, doorbellLine) {
		t.Fatalf("the running turn took %q, want the inbox doorbell", got)
	}
	if read := s.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Session: session}); read.Code != 0 || !strings.Contains(read.Stdout, "rebase onto main") {
		t.Fatalf("the agent reading its inbox mid-turn: %+v", read)
	}

	s.Stop()
	s.Start()
	app = s.App()
	register(t, s, lead, "lead")
	if !slices.ContainsFunc(app.Initial.Sessions, func(x protocol.Session) bool {
		return string(x.ID) == session && x.State == protocol.SessionStateWorking
	}) {
		t.Fatalf("after the restart the app was shown %+v, want %s still working", app.Initial.Sessions, session)
	}
	if sent := messaged(t, s, lead, session, "and run the linter"); sent.Status != protocol.AgentMsgStatusQueued || strings.Contains(sent.Detail, overtimeReceipt) {
		t.Fatalf("a message after the restart = %+v, want queued for the turn's end", sent)
	}

	s.AwaitArmed(sessionmonitor.OvertimeTimer)
	s.Advance(sessionmonitor.OvertimeAfter)
	if got := s.CodexServer().Prompted(codex.ConversationID); !strings.Contains(got, doorbellLine) {
		t.Fatalf("20 minutes after the restart the running turn took %q, want the inbox doorbell", got)
	}
	codex.ProgramStatus("state=done:app=codex")
	endedIdle(app, session, codex)
}

func TestAReasonThatChangesWhileTheConversationSettlesReachesTheApp(t *testing.T) {
	if os.Getenv("ATTN_E2E_GO_BIN") == "" {
		t.Skip("the Go daemon drops this reason and is about to be removed: run scripts/rust-target-tests.sh")
	}
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settling := s.PauseAt(pausepoint.ConversationSettled)
	s.AskAtEveryPoint()
	s.Start()
	app := s.App()
	session := s.Spawn(app, fakeagent.Codex, s.Path("shop"))
	codex := s.Launched(session)
	app.TypeLine(session, "find the flaky checkout test")
	settling.Await()
	codex.Prompted()
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return protocol.Deref(x.StateReason) == "bracket_open" })

	saved := s.PauseAt(pausepoint.MonitorRuntimeSaved + ":" + string(protocol.SessionStateWorking))
	codex.ProgramStatus("state=working:app=codex")
	saved.Await()
	saved.Release()
	settling.Release()
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return protocol.Deref(x.StateReason) == "program_working" })
}

func TestASharedCodexOnAnOutpostPastTwentyMinutesTakesItsMailInItsRunningTurn(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Codex)
	app := o.pair.App
	const lead = "lead-1111-2222"
	register(t, o.home, lead, "lead")
	shop := o.outpost.Path("shop")
	o.outpost.SetCodexFolderTrust(shop, "trusted")
	session, codex := o.spawn(fakeagent.Codex, shop)
	app.TypeLine(session, "find the flaky checkout test")
	codex.Prompted()
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
	if early := messaged(t, o.home, lead, session, "rebase onto main"); early.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message to a run under 20 minutes = %+v, want queued for the turn's end", early)
	}

	o.outpost.AwaitArmed(sessionmonitor.OvertimeTimer)
	o.outpost.FirePending(sessionmonitor.OvertimeTimer)
	if got := o.outpost.CodexServer().Prompted(codex.ConversationID); !strings.Contains(got, doorbellLine) || strings.Contains(got, "rebase") {
		t.Fatalf("the running turn on the outpost took %q, want one inbox doorbell and no message body", got)
	}
	if !explainsOvertime(t, o.home, session) {
		t.Error("attn state explain at the home names no overtime for the run on the outpost")
	}
	if read := o.outpost.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Terminal: app.Terminal(session), Dir: shop}); read.Code != 0 || !strings.Contains(read.Stdout, "rebase onto main") {
		t.Fatalf("the agent on the outpost reading its inbox mid-turn: %+v", read)
	}
	if late := messaged(t, o.home, lead, session, "and run the linter"); late.Status != protocol.AgentMsgStatusNotified || !strings.Contains(late.Detail, overtimeReceipt) {
		t.Fatalf("a message to the outpost run in overtime = %+v, want notified with %q", late, overtimeReceipt)
	}
	if got := o.outpost.CodexServer().Prompted(codex.ConversationID); !strings.Contains(got, doorbellLine) {
		t.Fatalf("the running turn on the outpost took %q, want the inbox doorbell", got)
	}
	endedIdle(app, session, codex)
}
