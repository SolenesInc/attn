package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

func TestMailForATenderWhoseSavedWorktreeIsStillComingBackWaitsForIt(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		repo := reopenRepoWithOrigin(t)
		worktree, driver, delegated := worktreeTender(t, w, repo, "feat/tended")
		if deleted := deleteThroughAttn(t, app, worktree); !deleted.Success {
			t.Fatalf("deleting %s: %s", worktree, protocol.Deref(deleted.Error))
		}
		puttingBack := w.PauseAt(pausepoint.SavedCheckoutPuttingBack)

		sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
		puttingBack.Await()
		w.advance(inbox.AttemptDelay)
		w.settle()
		noResumeBlocked(t, app, cli, delegated.SeedID)
		puttingBack.Release()

		if retried := driver.launched(); retried.Method != "driver.resume" {
			t.Fatalf("the tender's worktree came back and launched %+v, want the tender resumed", retried)
		}
		if _, err := os.Stat(filepath.Join(worktree, "README.md")); err != nil {
			t.Errorf("the tender resumed without its worktree: %v", err)
		}
	})
}

func TestASessionSharingAWorktreeThatIsComingBackStartsOnlyOnceItIsWhole(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	first := closedNestedSession(t, w.World, app, cli, repo, "feat/shared")
	second := w.Spawn(app, fakeagent.Codex, first.cwd)
	takeTurn(app, w.Launched(second), second)
	closeSession(t, cli, second, "done for now")
	awaitClosed(app, second)
	if deleted := deleteThroughAttn(t, app, first.worktree); !deleted.Success {
		t.Fatalf("deleting %s: %s", first.worktree, protocol.Deref(deleted.Error))
	}
	putBack := w.PauseAt(pausepoint.SavedCheckoutRestored)
	awaited := w.PauseAt(pausepoint.WorktreeReturnAwaited)

	reopen := func(session string) <-chan error {
		done := make(chan error, 1)
		go func() {
			_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)})
			done <- err
		}()
		return done
	}
	firstDone := reopen(first.session)
	putBack.Await()
	secondDone := reopen(second)
	settled := make(chan struct{})
	go func() {
		select {
		case err := <-secondDone:
			if err != nil {
				t.Errorf("reopening the second session: %v", err)
			}
		case <-time.After(fakeagent.HangGuard):
		}
		close(settled)
	}()
	joined := awaited.AwaitBefore(settled)
	if joined {
		awaited.Release()
	}
	putBack.Release()
	if err := <-firstDone; err != nil {
		t.Fatalf("reopening the first session: %v", err)
	}
	if !joined {
		t.Fatalf("the second session started in %s while the first was still putting its worktree back", first.cwd)
	}
	<-settled
	resumed := w.Launched(second)
	if resumed.Cwd != first.cwd {
		t.Fatalf("the second session came back in %q, want %s", resumed.Cwd, first.cwd)
	}
	if body, err := os.ReadFile(filepath.Join(first.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("web/app.txt came back as %q, %v", body, err)
	}
}

func TestAWaitingSeedWhoseTendersWorktreeIsGoneIsShownFromAStatAlone(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		repo := reopenRepoWithOrigin(t)
		worktree, _, delegated := worktreeTender(t, w, repo, "feat/tended")
		runGit(t, worktree, "switch", "-q", "--detach")
		removeOutsideAttn(t, worktree)

		shown := lifeShow(t, cli, delegated.SeedID)
		onlyGitKnows := "a detached HEAD"
		if continuation := shown.Seed.Continuation; continuation == nil || strings.Contains(protocol.Deref(continuation.ResumeReason), onlyGitKnows) {
			t.Errorf("seed show's continuation is %+v, want it decided without asking Git about %s", continuation, worktree)
		}
		if wait := shown.Seed.Wait; wait == nil || wait.Check == nil || strings.Contains(protocol.Deref(wait.Check.Reason), onlyGitKnows) {
			t.Errorf("seed show's wait is %+v, want its wake check decided without asking Git about %s", wait, worktree)
		}
	})
}
