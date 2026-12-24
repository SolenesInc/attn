package enginecompare_test

import (
	"encoding/json"
	"io"
	"net"
	"os/exec"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

const shellHarness = fakeagent.Harness(protocol.SessionAgentShell)

// successors are the daemons that open a home the Go daemon made: the Go daemon again, and the Rust one where the run
// names it.
func successors(t *testing.T, test func(t *testing.T, binary string)) {
	t.Run("go", func(t *testing.T) { test(t, testworld.AttnBinary(t)) })
	t.Run("rust", func(t *testing.T) { test(t, setting(t, "ATTN_COMPARE_ATTN")) })
}

func act(app *testworld.Peer, id string, cmd any) protocol.ProfileActionResultMessage {
	app.T.Helper()
	result := testworld.Request(app, cmd, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == id })
	if !result.Success {
		app.T.Fatalf("%s: %s", result.Action, protocol.Deref(result.Error))
	}
	return result
}

func named(id string) func(*protocol.SpawnSessionMessage) {
	return func(m *protocol.SpawnSessionMessage) { m.ID = protocol.SessionID(id) }
}

func desktopsOf(t *testing.T, app *testworld.Peer) string {
	t.Helper()
	raw, err := json.MarshalIndent(app.Initial.Desktops, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

func paneOf(t *testing.T, app *testworld.Peer, session string) (protocol.Desktop, protocol.DesktopPane) {
	t.Helper()
	for _, desktop := range app.Initial.Desktops {
		for _, pane := range desktop.Panes {
			if string(pane.SessionID) == session {
				return desktop, pane
			}
		}
	}
	t.Fatalf("no desktop shows session %s: %s", session, desktopsOf(t, app))
	return protocol.Desktop{}, protocol.DesktopPane{}
}

func closeSession(app *testworld.Peer, id string) {
	app.T.Helper()
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)})
	if closed := testworld.Await(app, protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == id }); !closed.Accepted {
		app.T.Fatalf("closing %s = %+v, want it accepted", id, closed)
	}
}

func TestADaemonTakesOverTheProfilesAndDesktopsOfTheGoDaemon(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
		s.Start()
		app := s.App()
		home := app.SelectedProfile()
		id := uuid.NewString()
		work := act(app, id, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: id, Name: "Work"}).Profile.ID
		shown, desktop, pane := s.RequestSpawn(app, shellHarness, s.Path("shown"))
		popped := s.Spawn(app, shellHarness, s.Path("popped"))
		id = uuid.NewString()
		act(app, id, protocol.DesktopDockTileMessage{Cmd: protocol.CmdDesktopDockTile, DesktopID: desktop, RequestID: id, TileID: "tile-docs", TileKind: "browser", TileParams: protocol.Ptr("https://example.test/"), Edge: protocol.LayoutDockEdgeRight})
		id = uuid.NewString()
		act(app, id, protocol.DesktopSetWantedColsMessage{Cmd: protocol.CmdDesktopSetWantedCols, DesktopID: desktop, RequestID: id, LeafID: pane, Cols: 90, AreaCols: 200})
		_, poppedPane := paneOf(t, s.AppOn(home), popped)
		id = uuid.NewString()
		act(app, id, protocol.DesktopPopOutLeafMessage{Cmd: protocol.CmdDesktopPopOutLeaf, DesktopID: desktop, RequestID: id, LeafID: poppedPane.PaneID, Frame: protocol.TileWindowFrame{X: 10, Y: 20, Width: 640, Height: 480}})
		app.Send(protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "chat_agents_enabled", Value: "true"})
		app.Sync()
		chat := s.Spawn(app, fakeagent.Codex, s.Path("chat"), func(m *protocol.SpawnSessionMessage) { m.Kind = protocol.Ptr(protocol.SessionKindChat) })
		inWork := s.Spawn(s.AppOn(work), shellHarness, s.Path("work"))
		before := s.AppOn(home)
		arranged := desktopsOf(t, before)
		_, chatPane := paneOf(t, before, chat)
		id = uuid.NewString()
		act(app, id, protocol.ProfileSelectMessage{Cmd: protocol.CmdProfileSelect, ProfileID: work, RequestID: id})
		s.Stop()

		s.StartBinary(binary)
		workApp := s.App()
		if got := workApp.SelectedProfile(); got != work {
			t.Fatalf("an app that names no profile gets %s, want the one used last, %s", got, work)
		}
		app = s.AppOn(home)
		if got := desktopsOf(t, app); got != arranged {
			t.Fatalf("the desktops are now %s\nwant them as they were: %s", got, arranged)
		}
		opened := s.Spawn(app, shellHarness, s.Path("opened"))
		closeSession(app, string(shown.ID))
		terminal := workApp.Terminal(inWork)
		workApp.Watch(inWork)
		workApp.Send(protocol.PtyResizeMessage{Cmd: protocol.CmdPtyResize, ID: protocol.TerminalID(terminal), Cols: 101, Rows: 37})
		testworld.Await(workApp, protocol.EventPtyResized, func(m protocol.PtyResizedMessage) bool { return string(m.ID) == terminal && m.Cols == 101 })
		workApp.TypeLine(inWork, "exit")
		testworld.Await(workApp, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == inWork })
		app.Sync()
		for _, event := range app.Received() {
			if id := protocol.Deref(event.ID); id == terminal || id == inWork || event.Session != nil && string(event.Session.ID) == inWork {
				t.Errorf("an app of another profile was told of the shell in Work: %+v", event)
			}
		}
		app = s.AppOn(home)
		after, _ := paneOf(t, app, opened)
		if !strings.Contains(after.TreeJson, "tile-docs") || strings.Contains(after.TreeJson, pane) {
			t.Errorf("after a shell opened and one closed the desktop is %s, want the tile kept and the closed pane gone", after.TreeJson)
		}
		if _, got := paneOf(t, app, chat); got != chatPane {
			t.Errorf("the chat's pane is now %+v, want %+v", got, chatPane)
		}
		paneOf(t, app, popped)
	})
}

// leaveOutMoments drops from the listed sessions what changes with every start.
func leaveOutMoments(answer any) {
	sessions, _ := answer.(map[string]any)["sessions"].([]any)
	for _, session := range sessions {
		delete(session.(map[string]any), "last_seen")
		delete(session.(map[string]any), "state_reason")
	}
}

func TestACommandFindsItsCallerAsOnTheGoDaemon(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		s.Start()
		app := s.App()
		home := app.SelectedProfile()
		id := uuid.NewString()
		work := act(app, id, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: id, Name: "Work"}).Profile.ID
		const first, twin, closed, other = "1f0a5c1e-0000-4000-8000-000000000001", "1f0a5c1e-0000-4000-8000-000000000002", "2f0a5c1e-0000-4000-8000-000000000003", "3f0a5c1e-0000-4000-8000-000000000004"
		for _, session := range []string{first, twin, closed} {
			s.Spawn(app, shellHarness, s.Path(session[:1]+session[35:]), named(session))
		}
		terminal := app.Terminal(first)
		closeSession(app, closed)
		s.Spawn(s.AppOn(work), shellHarness, s.Path("other"), named(other))
		s.Stop()

		var requests []string
		ask := func(fields map[string]any) {
			fields["cmd"], fields["command"] = "run_command", "agent list"
			raw, err := json.Marshal(fields)
			if err != nil {
				t.Fatal(err)
			}
			requests = append(requests, string(raw))
		}
		for _, profile := range []string{"", home, work, "work", " Work ", "none", "Default"} {
			for _, session := range []string{"", first, first[:30], twin[:8], closed, closed[:10], other, "session:" + other, "nobody"} {
				for _, caller := range []string{"", terminal, "nobody"} {
					fields := map[string]any{}
					for name, value := range map[string]string{"profile_id": profile, "session_id": session, "caller_id": caller} {
						if value != "" {
							fields[name] = value
						}
					}
					ask(fields)
				}
			}
		}
		ask(map[string]any{"args": map[string]any{"surprise": 1}})
		for _, caller := range []string{"", terminal} {
			raw, err := json.Marshal(map[string]any{"cmd": "query", "caller_id": caller})
			if err != nil {
				t.Fatal(err)
			}
			requests = append(requests, string(raw))
		}
		answers := func() (out []string) {
			for _, request := range requests {
				conn, err := net.Dial("unix", s.Socket)
				if err != nil {
					t.Fatal(err)
				}
				if _, err := io.WriteString(conn, request+"\n"); err != nil {
					t.Fatal(err)
				}
				var answer any
				if err := json.NewDecoder(conn).Decode(&answer); err != nil {
					t.Fatalf("%s: %v", request, err)
				}
				conn.Close()
				leaveOutMoments(answer)
				raw, err := json.Marshal(answer)
				if err != nil {
					t.Fatal(err)
				}
				out = append(out, string(raw))
			}
			return out
		}
		s.Start()
		want := answers()
		s.Stop()
		s.StartBinary(binary)
		got := answers()
		for n, request := range requests {
			if got[n] != want[n] {
				t.Errorf("%s\nanswers %s\nwant    %s", request, got[n], want[n])
			}
		}
		if distinct := slices.Compact(slices.Sorted(slices.Values(want))); len(distinct) < 8 {
			t.Errorf("the Go daemon gave only %d different answers to %d requests", len(distinct), len(requests))
		}
	})
}

func TestACloseThatARestartFinishesIsRecordedAsAttns(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		prepared := s.PauseAt(pausepoint.SessionTeardownPrepared)
		s.StartBinary(binary)
		app := s.App()
		id := s.Spawn(app, shellHarness, s.Path("shop"))
		app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)})
		prepared.Await()
		s.Kill()

		s.StartWith("ATTN_PAUSE_AT=")
		app = s.App()
		if slices.ContainsFunc(app.Initial.Sessions, func(x protocol.Session) bool { return string(x.ID) == id }) {
			testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == id })
		}
		s.Stop()
		s.StartBinary(testworld.AttnBinary(t))
		shown, err := s.Client().SessionShow(protocol.SessionID(id))
		if err != nil {
			t.Fatal(err)
		}
		if by := protocol.Deref(shown.Entry.ClosedBy); by != "attn" {
			t.Errorf("the close that the restart finished is recorded as by %q, want attn", by)
		}
	})
}

func launchOf(steps []protocol.LaunchStep) string {
	shape := make([]string, 0, len(steps))
	for _, step := range steps {
		shape = append(shape, string(step.Kind)+":"+string(step.State))
	}
	return strings.Join(shape, " ")
}

func TestTheGoDaemonFinishesALaunchThatAKillCut(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		stored := s.PauseAt(pausepoint.LaunchSessionStored)
		s.StartBinary(binary)
		id := uuid.NewString()
		s.App().Send(protocol.SpawnSessionMessage{
			Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(shellHarness), Cwd: s.Dir,
			Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
		})
		stored.Await()
		s.Kill()

		s.StartBinary(testworld.AttnBinary(t), "ATTN_PAUSE_AT=")
		testworld.AwaitSessionFromConnect(s.App(), id, func(x protocol.Session) bool {
			if x.Launch != nil && strings.Contains(launchOf(x.Launch.Steps), "failed") {
				t.Fatalf("the Go daemon could not finish the launch that a kill cut: %s", protocol.Deref(x.Launch.Steps[0].Error))
			}
			return x.Launch == nil
		})
	})
}

func TestTheRustDaemonSaysWhichStepOfALaunchARestartCut(t *testing.T) {
	s := testworld.NewStack(t)
	activating := s.PauseAt(pausepoint.AgentLaunchActivating)
	s.Start()
	repo := s.Path("shop")
	git := func(args ...string) {
		t.Helper()
		if out, err := exec.Command("git", append([]string{"-C", repo, "-c", "user.name=attn", "-c", "user.email=attn@example.com"}, args...)...).CombinedOutput(); err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
	}
	if out, err := exec.Command("git", "init", "-b", "main", repo).CombinedOutput(); err != nil {
		t.Fatalf("git init: %v\n%s", err, out)
	}
	git("commit", "--allow-empty", "-m", "first")
	app := s.App()
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(shellHarness), Cwd: repo, ProfileID: app.SelectedProfile(),
		Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Worktree: &protocol.LaunchWorktree{Branch: "brisk-heron"},
	})
	activating.Await()
	s.Kill()

	s.StartBinary(setting(t, "ATTN_COMPARE_ATTN"), "ATTN_PAUSE_AT=")
	cut := testworld.AwaitSessionFromConnect(s.App(), id, func(x protocol.Session) bool {
		return x.Launch != nil && strings.Contains(launchOf(x.Launch.Steps), "failed")
	})
	if got, want := launchOf(cut.Launch.Steps), "worktree:done terminal:failed"; !strings.HasSuffix(got, want) {
		t.Fatalf("the launch that a restart cut at its terminal shows %q, want it to end in %q", got, want)
	}
	s.Stop()

	s.StartBinary(testworld.AttnBinary(t), "ATTN_PAUSE_AT=")
	app = s.App()
	retried := testworld.Request(app, protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: "retry", SessionID: protocol.SessionID(id)},
		protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == "retry" })
	if !retried.Success {
		t.Errorf("the Go daemon cannot start the cut launch again: %s", protocol.Deref(retried.Error))
	}
}

func TestTheGoDaemonBringsAShellBackAfterARebootAndRemembersItsFolder(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		s.StartBinary(binary)
		app := s.App()
		id := s.Spawn(app, shellHarness, s.Path("shop"))
		closeSession(app, s.Spawn(app, shellHarness, s.Path("shop")))
		s.Stop()
		ptyhost.ReapDataDir(s.Dir)

		s.StartBinary(testworld.AttnBinary(t))
		app = s.App()
		found := testworld.Request(app, protocol.GetRecentLocationsMessage{Cmd: protocol.CmdGetRecentLocations, RequestID: protocol.Ptr("recent")},
			protocol.EventRecentLocationsResult, func(r protocol.RecentLocationsResultMessage) bool { return protocol.Deref(r.RequestID) == "recent" })
		if !slices.ContainsFunc(found.RecentLocations, func(l protocol.RecentLocation) bool { return l.Path == s.Path("shop") && l.UseCount == 2 }) {
			t.Errorf("the recent locations are %+v, want %s, used twice", found.RecentLocations, s.Path("shop"))
		}
		testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool { return x.State == protocol.SessionStateRecoverable })
		back := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(id), Cols: 100, Rows: 30},
			protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == id })
		if !back.Success {
			t.Errorf("the shell does not come back after a reboot: %s", protocol.Deref(back.Error))
		}
	})
}
