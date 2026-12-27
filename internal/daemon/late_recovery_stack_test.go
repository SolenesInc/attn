package daemon_test

import (
	"encoding/json"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyworker"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAShellOpenedWhileRecoveryStillRetriesKeepsItsLaunch(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	activating := s.PauseAt(pausepoint.AgentLaunchActivating)
	s.Start()
	app := s.App()
	old := sendSpawn(t, app, shellHarness, s.Path("old"))
	activating.Await()
	activating.Release()
	awaitSpawnResult(app, old)
	s.Reboot()
	leaveATerminalThatDoesNotAnswer(t, s)

	activating = s.PauseAt(pausepoint.AgentLaunchActivating)
	s.Start()
	app = s.App()
	opened := sendSpawn(t, app, shellHarness, s.Path("new"))
	activating.Await()
	for range 2 {
		s.AwaitArmed(daemon.PTYRecoveryRetryTimer)
		s.FirePending(daemon.PTYRecoveryRetryTimer)
	}
	testworld.AwaitSessionFromConnect(app, old, func(x protocol.Session) bool { return x.State == protocol.SessionStateRecoverable })
	activating.Release()

	if result := awaitSpawnResult(app, opened); !result.Success {
		t.Fatalf("the shell opened during recovery = %+v, want it started", result)
	}
	app.TypeLine(opened, "echo open-$((40+2))")
	app.AwaitScreen(opened, "open-42")
	for _, raw := range app.Log() {
		var event struct {
			Session  *protocol.Session  `json:"session"`
			Sessions []protocol.Session `json:"sessions"`
		}
		_ = json.Unmarshal(raw, &event)
		if event.Session != nil {
			event.Sessions = append(event.Sessions, *event.Session)
		}
		for _, shown := range event.Sessions {
			if string(shown.ID) == opened && (shown.State == protocol.SessionStateRecoverable || strings.Contains(launchShape(shown.Launch), "failed")) {
				t.Fatalf("recovery changed the shell opened after it began: %s, launch %s", shown.State, launchShape(shown.Launch))
			}
		}
	}
}

func TestAnAgentLostInARebootComesBackOnceRecoveryStopsRetryingItsTerminals(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	session := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	before := s.Launched(session)
	app.TypeLine(session, "add a discount field to checkout")
	before.Prompted()
	before.Reply("Done here. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	s.Reboot()
	leaveATerminalThatDoesNotAnswer(t, s)

	s.Start()
	for range 2 {
		s.AwaitArmed(daemon.PTYRecoveryRetryTimer)
		s.FirePending(daemon.PTYRecoveryRetryTimer)
	}
	if after := s.Launched(session); !after.Resumed || after.ConversationID != before.ConversationID {
		t.Fatalf("the agent came back as %q, want it resuming conversation %s", after.Argv, before.ConversationID)
	}
}

func leaveATerminalThatDoesNotAnswer(t *testing.T, s *testworld.Stack) {
	t.Helper()
	hosts, err := filepath.Glob(filepath.Join(s.Dir, "pty-hosts", "*", "hosts"))
	if err != nil || len(hosts) != 1 {
		t.Fatalf("terminal host folders are %v (%v), want one", hosts, err)
	}
	root := filepath.Dir(hosts[0])
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: filepath.Join(root, "sock", "silent.sock"), Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	listener.SetUnlinkOnClose(false)
	listener.Close()
	worker := exec.Command("cat")
	held, err := worker.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := worker.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		held.Close()
		_ = worker.Wait()
	})
	terminal := uuid.NewString()
	entry := ptyworker.RegistryEntry{
		Version: 1, DaemonInstanceID: filepath.Base(root), SessionID: terminal, WorkerPID: worker.Process.Pid,
		SocketPath: listener.Addr().String(), Agent: "shell", CWD: s.Dir, ControlToken: "silent",
	}
	if err := ptyworker.WriteRegistryAtomic(filepath.Join(root, "registry", terminal+".json"), entry); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(filepath.Join(root, "registry", terminal+".json")) })
}

func TestAnAgentNobodyOpensEndsAlthoughItsTerminalHostAnsweredTooLateAtTheStart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	session := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	run := s.Launched(session)
	terminal := app.Terminal(session)
	s.Stop()

	answer := s.SilenceRuntimeOf(terminal)
	silent := s.PauseAt(pausepoint.DaemonTerminalHostSilent)
	s.StartHeldAt(silent)
	answer()
	silent.Release()

	app = s.App()
	run.Exit(0)
	awaitClosed(app, session)
}

func TestClosingAShellWhoseTerminalJustStartedLeavesNoTerminal(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	started := s.PauseAt(pausepoint.LaunchTerminalStarted)
	closing := s.PauseAt(pausepoint.LaunchCloseWaiting)
	s.Start()
	app := s.App()
	id := sendSpawn(t, app, shellHarness, s.Path("shop"))
	started.Await()

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)})
	closing.Await()
	closing.Release()
	started.Release()

	if closed := testworld.Await(app, protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == id }); !closed.Accepted {
		t.Fatalf("closing the starting shell = %+v, want it accepted", closed)
	}
	if result := awaitSpawnResult(app, id); result.Success {
		t.Errorf("the shell closed while it started = %+v, want its launch refused", result)
	}
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == id })
	if app.Placed(id) {
		t.Errorf("the closed shell still has a pane")
	}
	if err := s.Client().RunCommand("agent list", protocol.SessionID(id), nil, nil); err == nil {
		t.Errorf("the closed shell is still in the record of sessions, want no trace of a shell that never opened")
	}
	s.Stop()
	left, err := filepath.Glob(filepath.Join(s.Dir, "pty-hosts", "*", "registry", "*.json"))
	if err != nil || len(left) != 0 {
		t.Errorf("terminals %v (%v) still run, want none", left, err)
	}
}

func TestTheDaemonLogTellsTheLocalTimeUpToItsLastLine(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	began := time.Now().UTC().Truncate(time.Second)
	s.StartWith("TZ=Asia/Tokyo")
	s.App()
	s.AwaitLogged("WebSocket client connected")
	s.Stop()
	raw, err := os.ReadFile(filepath.Join(s.Dir, "daemon.log"))
	if err != nil {
		t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSpace(string(raw)), "\n")
	for _, line := range []string{lines[0], lines[len(lines)-1]} {
		stamp, _, _ := strings.Cut(strings.TrimPrefix(line, "["), "]")
		at, err := time.ParseInLocation(time.DateTime, stamp, time.FixedZone("Tokyo", 9*60*60))
		if err != nil || at.Before(began) || at.After(time.Now()) {
			t.Errorf("the log says %q for a line written after %s (%v), want the time in Tokyo", line, began, err)
		}
	}
	if !strings.HasSuffix(string(raw), "\n") || !strings.Contains(string(raw), "WebSocket client connected") {
		t.Errorf("the log ends %q, want whole lines up to the stop", lines[len(lines)-1])
	}
}
