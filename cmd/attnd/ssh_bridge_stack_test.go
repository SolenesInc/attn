package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestSSHBridgeDetachesTheOutpostFromItsSessionAndReconnectsThroughTheHomeAgent(t *testing.T) {
	t.Parallel()
	home, remote := testworld.NewStack(t), testworld.NewStack(t)
	agent := filepath.Join(home.Dir, "caller-agent.sock")
	home.Vars = append(home.Vars, "SSH_AUTH_SOCK="+agent)
	remote.Vars = append(remote.Vars, "SSH_CONNECTION=the-starting-ssh-session", "SSH_AUTH_SOCK=/the-starting-ssh-session/agent")
	pair := testworld.PrepareOutpostPair(t, home, remote)
	pair.SSH.RequireAgent(agent)
	if got := home.Attn("daemon", "ensure"); got.Code != 0 || !strings.Contains(got.Stdout, `"started"`) {
		t.Fatalf("attn daemon ensure: %+v", got)
	}
	stopDaemon := func(s *testworld.Stack) {
		if result := s.Attn("daemon", "stop"); result.Code != 0 {
			t.Errorf("stop daemon started by ensure: %+v", result)
		}
	}
	t.Cleanup(func() { stopDaemon(home) })
	pair.Connect()
	t.Cleanup(func() { stopDaemon(remote) })
	beforeReconnect := pair.SSH.MasterAttempts()
	if beforeReconnect < 1 {
		t.Fatalf("batch master attempts after Add = %d, want at least 1", beforeReconnect)
	}
	id := home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	pair.App.TypeLine(id, "printf 'daemon-ssh-env-%s-%s\\n' \"${SSH_CONNECTION-unset}\" \"${SSH_AUTH_SOCK-unset}\"")
	pair.App.AwaitScreen(id, "daemon-ssh-env-unset-unset")
	pair.App.TypeLine(id, "printf 'before-master-exit-%s\\n' $$")
	pair.App.AwaitScreen(id, "before-master-exit-")
	mark := pair.App.EventCount()
	pair.SSH.ExitMaster(home, pair.Host)
	outpostStateSince(pair.App, "outpost", protocol.OutpostStateLost, mark)
	stopRetries := home.FireTimers(bridge.RetryTimer)
	outpostStateSince(pair.App, "outpost", protocol.OutpostStateConnected, mark)
	stopRetries()
	if attempts := pair.SSH.MasterAttempts(); attempts != beforeReconnect+1 {
		t.Fatalf("batch master attempts = %d, want %d (%d for Add + 1 for reconnect)", attempts, beforeReconnect+1, beforeReconnect)
	}
	terminal := protocol.TerminalID(pair.App.Terminal(id))
	result := testworld.Request(pair.App, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: terminal}, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return r.ID == terminal })
	if !result.Success {
		t.Fatal(protocol.Deref(result.Error))
	}
	pair.App.TypeLine(id, "printf 'after-master-exit-%s\\n' $$")
	pair.App.AwaitScreen(id, "after-master-exit-")
	t.Logf("attn daemon ensure kept SSH_AUTH_SOCK=%s for Add and reconnect; _bridge started the outpost daemon without SSH_*; its shell took typing before and after the master's exit", agent)
}

func TestBridgeExitsWhenDaemonClosesWhileStdinStaysOpen(t *testing.T) {
	t.Parallel()
	remote := testworld.NewStack(t)
	remote.Start()
	launch := func(sent string) *testworld.Running {
		t.Helper()
		input, writer, err := os.Pipe()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { input.Close(); writer.Close() })
		if _, err := writer.Write([]byte(sent)); err != nil {
			t.Fatal(err)
		}
		return remote.Launch(testworld.Invocation{Args: []string{"_bridge"}, Input: input})
	}
	if result := launch("neither TLS nor SSH, so the daemon closes after one byte\r\n").Wait(); result.Code != 0 {
		t.Fatalf("bridge did not finish cleanly after the daemon closed with input unread: %+v", result)
	}
	process := launch("SSH-2.0-test\r\n")
	process.AwaitStdout("SSH-2.0-Go")
	remote.Stop()
	result := process.Wait()
	if result.Code != 0 {
		t.Fatalf("bridge did not finish after daemon EOF: %+v", result)
	}
	t.Log("the daemon closed its bridge socket; _bridge exited while its stdin writer remained open")
}
