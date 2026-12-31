package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAgentLaunchUsesTheMachineExecutableSettingAndReloadReadsItAgain(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	executable := func(name string) string {
		path := filepath.Join(w.Dir, name)
		body := fmt.Sprintf("#!/bin/sh\nexport LAUNCHED_BY=%s\nexec %s/bin/claude \"$@\"\n", name, w.Dir)
		if err := fakeagent.WriteExecutable(path, []byte(body), 0o755); err != nil {
			t.Fatal(err)
		}
		return path
	}
	first, second := executable("first"), executable("second")
	setSetting(t, app, "claude_terminal_executable", first)
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	assertLauncher := func(want string) {
		t.Helper()
		run := w.Launched(session)
		if !slices.Contains(run.Env, "LAUNCHED_BY="+want) {
			t.Errorf("agent did not use machine executable %s", want)
		}
	}
	assertLauncher("first")
	setSetting(t, app, "claude_terminal_executable", second)
	launchIntentReload(t, app, session)
	assertLauncher("second")
}

func TestAnUnavailableHarnessIsRefusedNamingTheMachine(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	if err := os.Remove(filepath.Join(w.Dir, "bin", "claude")); err != nil {
		t.Fatal(err)
	}
	result, _, _ := w.RequestSpawn(app, fakeagent.Claude, w.Path("shop"))
	machine, err := os.Hostname()
	if err != nil {
		t.Fatal(err)
	}
	if result.Success || !strings.Contains(protocol.Deref(result.Error), machine) || !strings.Contains(protocol.Deref(result.Error), "claude") {
		t.Fatalf("missing harness = %+v, want a refusal naming claude and %s", result, machine)
	}
}

func TestAgentHooksReachTheLaunchingDaemonAndDefaultExecutableComesFromPath(t *testing.T) {
	for _, agent := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(agent), func(t *testing.T) {
			w := &world{World: prepareWorld(t, agent)}
			t.Setenv("ATTN_CLAUDE_EXECUTABLE", "")
			t.Setenv("ATTN_CODEX_EXECUTABLE", "")
			w.start()
			app := w.App()
			session := w.Spawn(app, agent, w.Path("shop"))
			run := w.Launched(session)
			if filepath.Base(run.Argv[0]) != string(agent) {
				t.Errorf("executable = %q, want the harness on this daemon's PATH", run.Argv[0])
			}
			hooks := run.Argv
			if agent == fakeagent.Codex {
				hooks = w.CodexServer().Argv()
			}
			if !strings.Contains(strings.Join(hooks, "\n"), w.Socket) {
				t.Errorf("hooks %q do not name the launching daemon's socket %s", hooks, w.Socket)
			}
			app.TypeLine(session, "price the cart")
			run.Prompted()
			working := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			run.Reply("Priced. <!-- attn:state=idle -->")
			testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		})
	}
}

func TestAFailedRespawnPlacementKeepsTheStoppedAgentsConversationAndUsage(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cwd := w.Path("shop")
	session := w.Spawn(app, fakeagent.Claude, cwd)
	run := w.Launched(session)
	app.TypeLine(session, "price the cart")
	run.Prompted()
	answer := "Priced. <!-- attn:state=idle -->"
	run.Reply(answer)
	awaitUsageTokens(app, session, claudeTokens(answer))
	run.Exit(143)
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == session })
	desktop, pane := placedPane(t, w, session)
	mustProfileRequest(app, protocol.DesktopRemoveLeafMessage{Cmd: protocol.CmdDesktopRemoveLeaf, RequestID: "unplace", DesktopID: desktop.ID, LeafID: pane}, "unplace")
	before := queriedSession(t, w.Client(), session)
	failed := testworld.Request(app, protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(session), Agent: string(fakeagent.Claude), Cwd: cwd,
		ProfileID: protocol.ProfileID(app.SelectedProfile()), Placement: &protocol.SessionPlacement{AskID: protocol.Ptr("missing-ask")}, Cols: 100, Rows: 30,
	}, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return string(r.ID) == session })
	if failed.Success || !strings.Contains(protocol.Deref(failed.Error), "placement rule") {
		t.Fatalf("respawn = %+v, want the placement refusal", failed)
	}
	after := queriedSession(t, w.Client(), session)
	if after.State != before.State || !reflect.DeepEqual(after.TerminalExit, before.TerminalExit) || !reflect.DeepEqual(after.Usage, before.Usage) {
		t.Fatalf("refused placement changed state/exit/usage: before=%+v after=%+v", before, after)
	}
	launchIntentReload(t, app, session)
	resumed := w.Launched(session)
	if !resumed.Resumed || resumed.ConversationID != run.ConversationID {
		t.Fatalf("retry resumed=%v conversation=%s, want %s", resumed.Resumed, resumed.ConversationID, run.ConversationID)
	}
	app.TypeLine(session, "price another cart")
	resumed.Prompted()
	resumed.Reply(answer)
	awaitUsageTokens(app, session, 2*claudeTokens(answer))
}

func TestATerminalLaunchRunsItsHarnessTerminalExecutableAndAReleasedKeyIsRefused(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	program := func(name, body string) string {
		path := filepath.Join(w.Dir, name)
		if err := fakeagent.WriteExecutable(path, []byte("#!/bin/sh\n"+body+"\n"), 0o755); err != nil {
			t.Fatal(err)
		}
		return path
	}

	claude := program("my-claude", fmt.Sprintf("export LAUNCHED_BY=my-claude\nexec %s/bin/claude \"$@\"", w.Dir))
	setSetting(t, app, "claude_terminal_executable", claude)
	if run := w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("shop"))); !slices.Contains(run.Env, "LAUNCHED_BY=my-claude") {
		t.Errorf("a Claude Code terminal ran %q, want claude_terminal_executable %s", run.Argv, claude)
	}

	driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true})
	awaitDriverAvailable(app, "snipe")
	snipe := program("my-snipe", "exec cat")
	setSetting(t, app, "snipe_terminal_executable", snipe)
	if _, launch := spawnDriven(w, app, driver, w.Path("cart")); launch.Executable != snipe {
		t.Errorf("the snipe plugin was asked to run %q, want snipe_terminal_executable %s", launch.Executable, snipe)
	}

	editor := program("my-editor", "exit 0") + " --wait"
	setSetting(t, app, "editor_executable", editor)
	if got := w.App().Initial.Settings["editor_executable"]; got != editor {
		t.Errorf("editor_executable reads %v, want %q as set", got, editor)
	}

	for _, released := range []string{"claude_executable", "snipe_executable", "default_model_claude", "default_effort_claude", "default_context_window_cap_claude"} {
		if result := trySetSetting(app, released, "x"); protocol.Deref(result.Success) || !strings.Contains(protocol.Deref(result.Error), "unknown setting") {
			t.Errorf("a write of the released key %s answered %+v, want an unknown setting", released, result)
		}
	}
}
