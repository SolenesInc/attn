package daemon_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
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
	agents := map[string]*fakeagent.Run{shop: lostRuntimeAgentAtRest(s, app, shop), api: lostRuntimeAgentAtRest(s, app, api)}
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

func lostRuntimeAgentAtRest(s *testworld.Stack, app *testworld.Peer, session string) *fakeagent.Run {
	s.T.Helper()
	run := s.Launched(session)
	app.Type(session, "add a discount field\r", userKeystroke)
	run.Prompted()
	run.Reply("Done. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	return run
}

func restartOnANewerHostBuild(t *testing.T, s *testworld.Stack) {
	t.Helper()
	s.Stop()
	s.UseSharedHostBinary(nextSharedHostBuild(t))
	s.Vars = append(s.Vars, "ATTN_PTY_SKIP_STARTUP_PROBE=")
	promoted := s.PauseAt(pausepoint.PtyHostPromoted)
	s.Start()
	promoted.Await()
	promoted.Release()
}

func nextSharedHostBuild(t *testing.T) string {
	t.Helper()
	current, err := os.ReadFile(testworld.SharedHostBinary(t))
	if err != nil {
		t.Fatal(err)
	}
	next := filepath.Join(t.TempDir(), "attn-pty-host")
	if err := fakeagent.WriteExecutable(next, append(current, 0), 0o700); err != nil {
		t.Fatal(err)
	}
	return next
}

func TestASigmaChatComesBackFromARestartWaitingOnTheApprovalItsServerAskedWhileTheDaemonWasDown(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Sigma))
	s.Start()
	app := s.App()
	setSetting(t, app, "sigma_enabled", "true")
	session := s.Spawn(app, fakeagent.Sigma, s.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("rename the orders table")
	})
	server := s.AppServer(fakeagent.Sigma)
	server.Prompted(session)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
	profile := app.SelectedProfile()

	s.Stop()
	server.AskApproval(session)
	s.Start()
	app = s.App()
	kept := testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStatePendingApproval })
	if kept.ProfileID != profile {
		t.Fatal("startup moved the session to another profile")
	}
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("after the restart the session shows in pane %+v, want its chat pane", pane)
	}
	if servers := s.AppServers(fakeagent.Sigma); servers != 1 {
		t.Fatalf("the startup started %d servers, want the existing one", servers)
	}
}
