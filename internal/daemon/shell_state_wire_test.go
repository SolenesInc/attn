package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAShellIsWorkingOnlyWhileACommandRunsWhateverItsRuntimeClaims(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	app, cli := w.App(), w.Client()
	shell := w.Spawn(app, shellHarness, w.Path("shop"))
	testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	terminal := app.Terminal(shell)
	attached := testworld.Request(app, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)},
		protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal })
	if !attached.Success {
		t.Fatalf("attach %s refused: %s", shell, protocol.Deref(attached.Error))
	}
	beforeCommand := len(sessionUpdatesOf(app, shell))

	app.TypeLine(shell, "cat")
	testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	beforeEOF := app.EventCount()
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: "\x04"})
	testworld.AwaitSince(app, beforeEOF, protocol.EventSessionStateChanged, func(change protocol.SessionStateChangedMessage) bool {
		s := change.Session
		return string(s.ID) == shell && s.State == protocol.SessionStateIdle && protocol.Deref(s.StateReason) == "at_prompt"
	})

	updates := sessionUpdatesOf(app, shell)
	for _, update := range updates[:beforeCommand] {
		if update.State != protocol.SessionStateLaunching && update.State != protocol.SessionStateIdle {
			t.Errorf("the shell was neither starting nor idle before any command ran:%s", describeUpdates(updates))
			break
		}
	}
	var stretches []protocol.SessionState
	for _, update := range updates {
		if protocol.Deref(update.TurnOwed) {
			t.Errorf("the shell owed the user a turn:%s", describeUpdates(updates))
			break
		}
		if update.State == protocol.SessionStateWorking && !strings.HasPrefix(protocol.Deref(update.StateReason), "heartbeat_busy") {
			t.Errorf("the shell worked for a reason other than its foreground command:%s", describeUpdates(updates))
		}
		if len(stretches) == 0 || stretches[len(stretches)-1] != update.State {
			stretches = append(stretches, update.State)
		}
	}
	if len(stretches) < 2 || stretches[len(stretches)-2] != protocol.SessionStateWorking || stretches[len(stretches)-1] != protocol.SessionStateIdle ||
		countShellStateStretches(stretches, protocol.SessionStateWorking) != 1 {
		t.Errorf("the shell went through %v, want one working stretch while cat ran, idle otherwise:%s", stretches, describeUpdates(updates))
	}

	observations := stateExplainOf(t, cli, shell).Observations
	workerClaims := 0
	for _, obs := range observations {
		if obs.Source != "worker_info" || obs.Claim != protocol.StateWorking {
			continue
		}
		workerClaims++
		if obs.Outcome != "vetoed" || protocol.Deref(obs.Reason) != "resolver_owned" {
			t.Errorf("the worker's working claim was %s (%s), want vetoed as resolver_owned:\n%s", obs.Outcome, protocol.Deref(obs.Reason), describeStateExplain(observations))
		}
	}
	if workerClaims == 0 {
		t.Errorf("the worker never claimed the shell was working:\n%s", describeStateExplain(observations))
	}
	exitShells(app, shell)
}

func countShellStateStretches(stretches []protocol.SessionState, state protocol.SessionState) int {
	count := 0
	for _, s := range stretches {
		if s == state {
			count++
		}
	}
	return count
}
