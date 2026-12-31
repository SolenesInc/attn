package main_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAgentsKeepAnsweringThroughEveryRelaunchWithNoUsableHost(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	s.StartBinary(testworld.AttnBinaryWithSnapshotFormat(t, "current"), "ATTN_PTY_HOST_BINARY="+ptyhosttest.Variant(t, "current"))
	u := &releaseUpdate{Stack: s, t: t}
	onTheHost := s.App()
	claude, codex := u.spawnAgent(onTheHost, fakeagent.Claude), u.spawnAgent(onTheHost, fakeagent.Codex)
	u.assertParent(claude.run, "attn-pty-host")
	u.assertParent(codex.run, "attn-pty-host")
	s.Stop()

	reloaded := s.PauseAt(pausepoint.SessionAgentReloadAttempted)
	s.StartBinary(testworld.AttnBinaryWithSnapshotFormat(t, "next"), "ATTN_PTY_HOST_BINARY="+filepath.Join(s.Dir, "no-host"))
	app := s.App()
	u.assertSpawnRefused(app, "Reinstall attn")
	u.turn(app, claude, "after the update")
	u.turn(app, codex, "after the update")

	result := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(claude.session), Cols: 100, Rows: 30},
		protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == claude.session })
	if refusal := protocol.Deref(result.Error); result.Success || !strings.Contains(refusal, "shared terminal host is unavailable") || !strings.Contains(refusal, "Reinstall attn") {
		t.Fatalf("a reload with no usable host answered %+v, want a refusal that says how to get the host", result)
	}
	t.Logf("reload refused: %s", protocol.Deref(result.Error))
	u.turn(app, claude, "after the refused reload")

	pin := testworld.Request(app, protocol.SetSessionContextWindowCapMessage{Cmd: protocol.CmdSetSessionContextWindowCap, SessionID: protocol.SessionID(claude.session), Cap: 500000},
		protocol.EventSessionContextWindowCapResult, func(r protocol.SessionContextWindowCapResultMessage) bool {
			return string(r.SessionID) == claude.session
		})
	if !pin.Success {
		t.Fatalf("pin the agent to 500000: %s", protocol.Deref(pin.Error))
	}
	reloaded.Await()
	reloaded.Release()
	u.turn(app, claude, "after the cap change")

	requestID := uuid.NewString()
	restarted := testworld.Request(app, protocol.RestartSharedCodexMessage{Cmd: protocol.CmdRestartSharedCodex, ProfileID: protocol.ProfileID(app.SelectedProfile()), RequestID: protocol.Ptr(requestID)},
		protocol.EventRestartSharedCodexResult, func(m protocol.RestartSharedCodexResultMessage) bool { return protocol.Deref(m.RequestID) == requestID })
	if !restarted.Success {
		t.Fatalf("restart shared Codex: %s", protocol.Deref(restarted.Error))
	}
	failed := testworld.Await(app, protocol.EventSharedCodexChanged, func(m protocol.SharedCodexChangedMessage) bool {
		return m.SharedCodex != nil && m.SharedCodex.Restart == protocol.SharedCodexRestartFailed
	})
	if refusal := protocol.Deref(failed.SharedCodex.Error); !strings.Contains(refusal, "Reinstall attn") {
		t.Fatalf("the restart failed with %q, want the remedy for the missing host", refusal)
	}
	t.Logf("restart refused: %s", protocol.Deref(failed.SharedCodex.Error))
	u.turn(app, codex, "after the refused restart")
}
