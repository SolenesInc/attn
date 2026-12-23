package main_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADaemonPatchedWithAnotherBuildReportsItAndRunsShellsOnTheHostOfItsSnapshotFormat(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.StartBinary(testworld.AttnBinaryWithSnapshotFormat(t, "next"), "ATTN_PTY_HOST_BINARY="+ptyhosttest.Variant(t, "next"))
	app := s.App()
	if got := protocol.Deref(app.Initial.SourceFingerprint); got != "git:snapshot-format-next" {
		t.Errorf("the daemon reports source fingerprint %q, want the patched git:snapshot-format-next", got)
	}
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("next"))
	app.TypeLine(shell, "echo next-$((40+2))")
	app.AwaitScreen(shell, "next-42")
	terminal := app.Terminal(shell)
	attached := testworld.Request(app, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)},
		protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal })
	if attached.Snapshot == nil || protocol.Deref(attached.Snapshot.Format) != "next" {
		t.Fatalf("the shell's snapshot is %+v, want it in the patched format next", attached.Snapshot)
	}
}
