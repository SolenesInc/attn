package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASaveOrRestoreCutOffByACrashSettlesWhenTheDaemonStarts(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	start := func() {
		t.Helper()
		s.Start()
		<-settled
	}
	crashAt := func(point string, act func()) {
		t.Helper()
		s.Stop()
		s.StartCrashingAt(point)
		<-settled
		act()
		s.AwaitCrash()
		start()
	}
	deleteSent := func(path string) func() {
		return func() {
			s.App().Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path})
		}
	}
	reopenSent := func(session string) func() {
		return func() {
			cli := s.Client()
			go func() { _, _ = cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}) }()
		}
	}
	intact := func(name string, saved savedWorktree) {
		t.Helper()
		if body, err := os.ReadFile(filepath.Join(saved.cwd, "app.txt")); err != nil || string(body) != "first\n" {
			t.Errorf("%s: the worktree at %s holds %q, %v after the restart; want it untouched", name, saved.worktree, body, err)
		}
	}
	reopensInPlace := func(name string, saved savedWorktree) {
		t.Helper()
		if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
			t.Fatalf("%s: reopen after the restart: %v", name, err)
		}
		if resumed := s.Launched(saved.session); resumed.Cwd != saved.cwd || resumed.ConversationID != saved.conversation {
			t.Errorf("%s: resumed in %s on %s, want %s on %s", name, resumed.Cwd, resumed.ConversationID, saved.cwd, saved.conversation)
		}
		intact(name, saved)
		if refs := savedCheckoutRefs(t, saved.repo); len(refs) != 0 {
			t.Errorf("%s: saved checkout refs after the reopen = %v, want none", name, refs)
		}
	}
	start()
	repo := reopenRepoWithOrigin(t)
	closed := func(branch string) savedWorktree {
		return closedNestedSession(t, s.World, s.App(), s.Client(), repo, branch)
	}

	for _, point := range []string{pausepoint.SavedCheckoutBegun, pausepoint.SavedCheckoutRecorded} {
		saved := closed("feat/" + point)
		crashAt(point, deleteSent(saved.worktree))
		intact(point, saved)
		if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
			t.Errorf("%s: saved checkout refs after the restart = %v, want the unused generation released", point, refs)
		}
		if deleted := deleteThroughAttn(t, s.App(), saved.worktree); !deleted.Success {
			t.Errorf("%s: deleting again after the restart: %s", point, protocol.Deref(deleted.Error))
		}
		reopensInPlace(point, saved)
	}

	for _, point := range []string{pausepoint.SavedCheckoutRestoring, pausepoint.SavedCheckoutRestored} {
		saved := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/"+point)
		crashAt(point, reopenSent(saved.session))
		reopensInPlace(point, saved)
	}

	removed := closed("feat/removed")
	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRemoved)
	<-settled
	deleteSent(removed.worktree)()
	s.AwaitCrash()
	held := s.PauseAt(pausepoint.DaemonStartupRecovery)
	s.StartHeldAt(held)
	if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(removed.session)}); err == nil || !strings.Contains(err.Error(), "settling") {
		t.Errorf("reopen before the leftover save settled answered %v, want it refused while attn settles", err)
	}
	if err := s.Client().DeleteWorktree(removed.worktree); err == nil || !strings.Contains(err.Error(), "settling") {
		t.Errorf("delete before the leftover save settled answered %v, want it kept while attn settles", err)
	}
	if _, err := os.Stat(removed.worktree); !os.IsNotExist(err) {
		t.Errorf("a request before the settle put %s back: %v", removed.worktree, err)
	}
	held.Release()
	<-settled
	if verdict := reopenVerdict(t, s.Client(), removed.session); !verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Warning), "saved") {
		t.Errorf("verdict after a crash between removing and recording it = %+v (%q, %q); want a plain reopen from the saved checkout",
			verdict, protocol.Deref(verdict.Reason), protocol.Deref(verdict.Warning))
	}
	reopensInPlace(pausepoint.SavedCheckoutRemoved, removed)
}
