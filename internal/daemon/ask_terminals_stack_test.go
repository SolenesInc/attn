package daemon_test

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func askHolds(bindings []protocol.TerminalBinding, askID string, session protocol.SessionID) bool {
	return slices.ContainsFunc(bindings, func(b protocol.TerminalBinding) bool {
		return b.SessionID == session && protocol.Deref(b.AskID) == askID
	})
}

func awaitAskHolds(app *testworld.Peer, askID string, session protocol.SessionID) {
	app.T.Helper()
	testworld.Await(app, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
		return askHolds(m.TerminalBindings, askID, session)
	})
}

func sessionListed(t *testing.T, cli *client.Client, id protocol.SessionID) bool {
	t.Helper()
	sessions, err := cli.Query("")
	if err != nil {
		t.Fatalf("query sessions: %v", err)
	}
	return slices.ContainsFunc(sessions, func(s protocol.Session) bool { return s.ID == id })
}

func spawnInAsk(s *testworld.Stack, app *testworld.Peer, cwd, askID string, opts ...func(*protocol.SpawnSessionMessage)) protocol.SessionID {
	s.T.Helper()
	return protocol.SessionID(s.Spawn(app, shellHarness, cwd, append(opts, func(m *protocol.SpawnSessionMessage) {
		m.Placement = &protocol.SessionPlacement{AskID: protocol.Ptr(askID)}
	})...))
}

func TestAnAskHeldShellOutlivesARestartAndEndsWhenItsAskClosedWhileTheDaemonWasDown(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	settled := s.PassesOf(pausepoint.AskTerminalsSettled)
	s.Start()
	<-settled
	app := s.App()
	setSetting(t, app, "asks_enabled", "true")
	asker := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	asked, err := s.Client().AskOpen(protocol.SessionID(asker), "", cacheAsk, "", s.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	shell := spawnInAsk(s, app, s.Path("shell"), asked.ID)
	awaitAskHolds(app, asked.ID, shell)

	s.Stop()
	s.Start()
	<-settled
	if !askHolds(s.App().Initial.TerminalBindings, asked.ID, shell) || !sessionListed(t, s.Client(), shell) {
		t.Fatalf("after a restart ask %s no longer holds shell %s", asked.ID, shell)
	}

	s.Stop()
	s.StartCrashingAt(pausepoint.AskTerminalsSettling)
	<-settled
	s.App().Send(protocol.AskAnswerMessage{Cmd: protocol.CmdAskAnswer, RequestID: "answer", AskID: asked.ID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}}})
	s.AwaitCrash()
	s.Start()
	<-settled
	if sessionListed(t, s.Client(), shell) {
		t.Errorf("ask %s was answered just before the daemon went down, and the next daemon kept its shell %s", asked.ID, shell)
	}
}

func TestAShellHeldByAMachinesOwnAskEndsWithTheAskAfterTheMachineJoinsAHome(t *testing.T) {
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost.Start()
	app := outpost.App()
	setSetting(t, app, "asks_enabled", "true")
	asker := outpost.Spawn(app, fakeagent.Claude, outpost.Path("shop"))
	run := outpost.Launched(asker)
	asked, err := outpost.Client().AskOpen(protocol.SessionID(asker), "", cacheAsk, "", outpost.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	shell := spawnInAsk(outpost, app, outpost.Path("shell"), asked.ID)
	awaitAskHolds(app, asked.ID, shell)

	pair := testworld.PrepareOutpostPair(t, home, outpost)
	home.Start()
	pair.Connect()
	run.Exit(0)
	awaitClosed(app, string(shell))
}

func TestAnOutpostKeepsItsAskHeldShellsThroughItsRestartAndTheHomeEndsEachOnceItsAskIsAnswered(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t)
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	homeSettled := home.PassesOf(pausepoint.AskTerminalsSettled)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	<-homeSettled
	recovered.Await()
	recovered.Release()
	app, cli := pair.App, home.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := home.Spawn(app, fakeagent.Claude, home.Path("shop"))
	openAsk := func() *protocol.Ask {
		t.Helper()
		asked, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", home.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		return asked
	}
	kept, answered := openAsk(), openAsk()
	onTheOutpost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
	keptShell := spawnInAsk(home, app, outpost.Path("far"), kept.ID, onTheOutpost)
	answeredShell := spawnInAsk(home, app, outpost.Path("far-answered"), answered.ID, onTheOutpost)
	awaitAskHolds(app, kept.ID, keptShell)
	awaitAskHolds(app, answered.ID, answeredShell)

	mark := len(app.Log())
	pair.Disconnect()
	awaitOutpostState(app, mark, pair.Host, protocol.OutpostStateLost)
	answerCacheAsk(t, app, answered.ID)
	<-homeSettled
	if !sessionListed(t, cli, answeredShell) {
		t.Fatalf("shell %s ended while its outpost was away", answeredShell)
	}

	outpost.Stop()
	settled := outpost.PauseAt(pausepoint.AskTerminalsSettled)
	outpost.StartHeldAt(settled)
	settled.Release()
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	recovered.Await()
	recovered.Release()
	stopRetries()
	awaitClosed(app, string(answeredShell))
	if !sessionListed(t, cli, keptShell) {
		t.Fatalf("the outpost's restart ended shell %s, which ask %s still holds", keptShell, kept.ID)
	}

	answerCacheAsk(t, app, kept.ID)
	awaitClosed(app, string(keptShell))
}
