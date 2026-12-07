package main_test

import (
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOutpostCodexServerStopsWhenItsLastTerminalIsRemovedBeforeItsKillArrives(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	killing := home.PauseAt(pausepoint.SessionTeardownKilling)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	id := home.Spawn(pair.App, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(pair.App.Terminal(id))
	pair.App.TypeLine(id, "before closing")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	server := outpost.CodexServer()
	closing := make(chan error, 1)
	go func() { closing <- home.Client().Unregister(protocol.SessionID(id)) }()
	killing.Await()
	server.AwaitStopped()
	killing.Release()
	if err := <-closing; err != nil {
		t.Fatal(err)
	}
	t.Log("the outpost removed the closed session's terminal before home's kill, and its Codex app-server stopped")
}

func TestAnInterruptedOutpostCodexCloseReleasesItsServerAfterReconnect(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	drained := outpost.PauseAt(pausepoint.AgentCloseDrained)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	id := home.Spawn(pair.App, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(pair.App.Terminal(id))
	pair.App.TypeLine(id, "before closing")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	server := outpost.CodexServer()
	other := home.Spawn(pair.App, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	keeper := outpost.LaunchedCarrying(pair.App.Terminal(other))
	pair.App.TypeLine(other, "keep another conversation open")
	keeper.Prompted()
	keeper.Reply("Ready too. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(pair.App, other, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	closing := make(chan error, 1)
	go func() { closing <- home.Client().Unregister(protocol.SessionID(id)) }()
	drained.Await()
	pair.Disconnect()
	if err := <-closing; err == nil {
		t.Fatal("close succeeded after losing its drain reply")
	}
	drained.Release()
	mark := len(pair.App.Log())
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	outpostStateSince(pair.App, "outpost", protocol.OutpostStateConnected, mark)
	stopRetries()
	if err := home.Client().Unregister(protocol.SessionID(id)); err != nil {
		t.Fatal(err)
	}
	server.AwaitArchived(agent.ConversationID)
	if err := home.Client().Unregister(protocol.SessionID(other)); err != nil {
		t.Fatal(err)
	}
	server.AwaitStopped()
	t.Log("lost drain reply; retried close archives the conversation and releases its unused Codex app-server")
}
