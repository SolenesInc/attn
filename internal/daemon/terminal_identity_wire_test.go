package daemon_test

import (
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAPluginCloseInterruptedAfterItsPaneDisappearsRecoversOnRestart(t *testing.T) {
	s := testworld.NewStack(t)
	s.StartCrashingAt("session-close-before-driver-notification")
	app := s.App()
	driver := dialDriverAt(t, s.DialUnix, "snipe-plugin")
	driver.register("snipe", map[string]bool{"state_reporting": true})
	awaitDriverAvailable(app, "snipe")
	session := s.Spawn(app, scriptedAgent, s.Path("shop"))
	run := driver.launched()
	if run.SessionID == session {
		t.Fatal("fixture did not create distinct terminal and session identities")
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	s.AwaitCrash()
	recovering := s.PauseAt(pausepoint.DaemonStartupRecovery)
	s.StartHeldAt(recovering)
	driver = dialDriverAt(t, s.DialUnix, "snipe-plugin")
	driver.register("snipe", map[string]bool{"state_reporting": true})
	recovering.Release()
	notification := driver.closed()
	if notification.RunID != run.RunID || notification.SessionID != run.SessionID {
		t.Fatalf("recovered close notification=%+v, want run %s in terminal %s", notification, run.RunID, run.SessionID)
	}
	closed := showSession(t, s.Client(), session)
	if protocol.Deref(closed.ClosedAt) == "" {
		t.Fatal("restart lost the committed close")
	}
}

func TestUnplacedAgentsKeepTheirTerminalAcrossPlacementAndRestart(t *testing.T) {
	for _, action := range []string{"show", "move"} {
		t.Run(action, func(t *testing.T) {
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
			s.Start()
			app := s.App()
			session := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
			run := s.Launched(session)
			terminal := protocol.TerminalID(app.Terminal(session))
			profile := app.SelectedProfile()
			view := viewProfile(t, &world{World: s.World}, profile)
			desktop, pane := view.paneOf(t, session)
			request := uuid.NewString()
			mustProfileRequest(app, protocol.DesktopRemoveLeafMessage{Cmd: protocol.CmdDesktopRemoveLeaf, RequestID: request, DesktopID: desktop.ID, LeafID: pane}, request)
			caller, err := s.Client().CallerSession(terminal)
			if err != nil || caller != protocol.SessionID(session) {
				t.Fatalf("unplaced caller %s: %v", caller, err)
			}
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: "/clear\r"})
			if got := run.Prompted(); got != "/clear" {
				t.Fatalf("prompt %q", got)
			}
			successor := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
				return e.Session != nil && string(protocol.Deref(e.Session.Succeeds)) == session
			}).Session
			session = string(successor.ID)
			s.Stop()
			s.Start()
			app = s.App()
			caller, err = s.Client().CallerSession(terminal)
			if err != nil || caller != successor.ID {
				t.Fatalf("recovered caller %s: %v", caller, err)
			}
			switch action {
			case "show":
				if result := requestShowSession(app, session); !result.Success {
					t.Fatal(protocol.Deref(result.Error))
				}
			case "move":
				if err := s.Client().RunCommand("terminal move", successor.ID, map[string]any{"terminal": string(terminal), "desktop": desktop.ID}, new(protocol.TerminalMoveResult)); err != nil {
					t.Fatal(err)
				}
			}
			if got := app.Terminal(session); got != string(terminal) {
				t.Fatalf("placement changed terminal from %s to %s", terminal, got)
			}
			app.TypeLine(session, "same process")
			if got := run.Prompted(); got != "same process" {
				t.Fatalf("recovered prompt %q", got)
			}
			current, leaf := viewProfile(t, &world{World: s.World}, profile).paneOf(t, session)
			request = uuid.NewString()
			mustProfileRequest(app, protocol.DesktopRemoveLeafMessage{Cmd: protocol.CmdDesktopRemoveLeaf, RequestID: request, DesktopID: current.ID, LeafID: leaf}, request)
			closeSession(t, s.Client(), session, "done while unplaced")
			testworld.Await(app, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
				for _, binding := range m.TerminalBindings {
					if binding.TerminalID == terminal {
						return false
					}
				}
				return true
			})
			s.Stop()
			s.Start()
			caller, err = s.Client().CallerSession(terminal)
			if err != nil || caller != "" {
				t.Fatalf("closed terminal still maps to %s: %v", caller, err)
			}

		})
	}
}

func TestAnExplicitTerminalIdentityKeepsHooksIndependentOfAnOuterSharedCodex(t *testing.T) {
	t.Setenv("ATTN_CODEX_SHARED_PROFILE", "outer-profile")
	t.Setenv("CODEX_THREAD_ID", "outer-conversation")
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		session := w.Spawn(app, harness, w.Path(string(harness)))
		agent := w.Launched(session)
		app.TypeLine(session, "review the checkout")
		agent.Prompted()
		testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
		agent.Reply("Review ready. Change the rounding? <!-- attn:state=waiting_input -->")
		testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWaitingInput })
	}
}
