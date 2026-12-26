package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestEveryTerminalComesBackWhenItsSharedHostDies(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	s.Start()
	app := s.App()
	shop := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	api := s.Spawn(app, fakeagent.Codex, s.Path("api"))
	shopRun, shopAtRest := lostRuntimeAgentAtRest(s, app, shop, protocol.SessionStateWaitingInput)
	apiRun, apiAtRest := lostRuntimeAgentAtRest(s, app, api, protocol.SessionStateIdle)
	agents := map[string]*fakeagent.Run{shop: shopRun, api: apiRun}
	atRest := map[string]protocol.Session{shop: shopAtRest, api: apiAtRest}
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shell"))
	shopTerminal := protocol.TerminalID(app.Terminal(shop))
	shellTerminal := protocol.TerminalID(app.Terminal(shell))
	app.Send(protocol.PtyResizeMessage{Cmd: protocol.CmdPtyResize, ID: shopTerminal, Cols: 101, Rows: 37})
	testworld.Await(app, protocol.EventPtyResized, func(m protocol.PtyResizedMessage) bool { return m.ID == shopTerminal && m.Cols == 101 })
	mark := len(app.Log())

	s.KillRuntimeOf(string(shopTerminal))

	for session, first := range agents {
		revived := s.Launched(session)
		if !revived.Resumed || revived.ConversationID != first.ConversationID {
			t.Errorf("session %s came back as %q, want it resuming conversation %s", session, revived.Argv, first.ConversationID)
		}
		testworld.AwaitSessionSince(app, mark, session, func(x protocol.Session) bool {
			return x.State == atRest[session].State && x.StateUpdatedAt != atRest[session].StateUpdatedAt
		})
		app.TypeLine(session, "still there?")
		if prompt := revived.Prompted(); prompt != "still there?" {
			t.Errorf("session %s was prompted %q, want what was typed", session, prompt)
		}
		revived.Reply("Here. <!-- attn:state=idle -->")
		testworld.AwaitSessionSince(app, mark, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	}
	testworld.AwaitSince(app, mark, protocol.EventRuntimeRespawned, func(m protocol.RuntimeRespawnedMessage) bool { return m.ID == shellTerminal })
	attached := testworld.Request(app, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: shopTerminal},
		protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return r.ID == shopTerminal })
	if protocol.Deref(attached.Cols) != 101 || protocol.Deref(attached.Rows) != 37 {
		t.Errorf("session %s came back at %dx%d, want the 101x37 its pane asked for", shop, protocol.Deref(attached.Cols), protocol.Deref(attached.Rows))
	}
	for _, event := range app.Received() {
		if event.Event == protocol.EventSessionExited {
			t.Errorf("the app was told terminal %s exited, want it brought back", protocol.Deref(event.ID))
		}
	}
}

func TestAShellComesBackAtItsSizeWhenItsTerminalHostDies(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	app := s.App()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shell"))
	terminal := protocol.TerminalID(app.Terminal(shell))
	app.TypeLine(shell, "echo before-$((40+2))")
	app.AwaitScreen(shell, "before-42")
	app.Send(protocol.PtyResizeMessage{Cmd: protocol.CmdPtyResize, ID: terminal, Cols: 101, Rows: 37})
	testworld.Await(app, protocol.EventPtyResized, func(m protocol.PtyResizedMessage) bool { return m.ID == terminal && m.Cols == 101 })
	mark := len(app.Log())

	s.KillRuntimeOf(string(terminal))

	testworld.AwaitSince(app, mark, protocol.EventRuntimeRespawned, func(m protocol.RuntimeRespawnedMessage) bool { return m.ID == terminal })
	attached := testworld.Request(app, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: terminal},
		protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return r.ID == terminal })
	if protocol.Deref(attached.Cols) != 101 || protocol.Deref(attached.Rows) != 37 {
		t.Errorf("the shell came back at %dx%d, want the 101x37 its pane asked for", protocol.Deref(attached.Cols), protocol.Deref(attached.Rows))
	}
	app.TypeLine(shell, "echo back-$((40+2))")
	app.AwaitScreen(shell, "back-42")
}

func TestAnAgentWhoseTerminalHostDiesBeforeItsFirstTurnComesBackWithItsOpeningPrompt(t *testing.T) {
	t.Parallel()
	const prompt = "Investigate the retry queue"
	s := testworld.NewStack(t)
	s.Start()
	app := s.TrustedApp()
	driver := dialDriverAt(t, s.DialUnix, "snipe-plugin")
	driver.register("snipe", map[string]bool{"initial_prompt": true, "resume": true, "state_reporting": true})
	awaitDriverAvailable(app, "snipe")
	session := s.Spawn(app, "snipe", s.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr(prompt)
	})
	first := driver.launched()

	s.KillRuntimeOf(app.Terminal(session))

	if revived := driver.launched(); revived.RunID == first.RunID || revived.InitialPrompt != prompt {
		t.Fatalf("the agent came back as run %s with opening prompt %q, want a new run with %q", revived.RunID, revived.InitialPrompt, prompt)
	}
}

func lostRuntimeAgentAtRest(s *testworld.Stack, app *testworld.Peer, session string, state protocol.SessionState) (*fakeagent.Run, protocol.Session) {
	s.T.Helper()
	run := s.Launched(session)
	app.Type(session, "add a discount field\r", userKeystroke)
	run.Prompted()
	run.Reply("Done. <!-- attn:state=" + string(state) + " -->")
	return run, testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == state })
}
