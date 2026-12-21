package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type coordPauseRoute struct {
	target  string
	hit     chan struct{}
	release chan struct{}
}

func (r *coordPauseRoute) Hold(name string, _ error) {
	if name != r.target {
		return
	}
	select {
	case <-r.hit:
	default:
		close(r.hit)
	}
	<-r.release
}

func (r *coordPauseRoute) Armed() []string { return []string{r.target} }

func runGitForCoordTest(t *testing.T, dir string, args ...string) {
	t.Helper()
	cmd := exec.Command("git", args...)
	cmd.Dir = dir
	cmd.Env = append(os.Environ(),
		"GIT_AUTHOR_NAME=Test",
		"GIT_AUTHOR_EMAIL=test@example.com",
		"GIT_COMMITTER_NAME=Test",
		"GIT_COMMITTER_EMAIL=test@example.com",
	)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("git %v in %s: %v\n%s", args, dir, err, out)
	}
}

func initRepoForCoordTest(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	repo := filepath.Join(dir, "repo")
	if err := os.MkdirAll(repo, 0o755); err != nil {
		t.Fatal(err)
	}
	runGitForCoordTest(t, repo, "init", "-q", "-b", "main")
	if err := os.WriteFile(filepath.Join(repo, "README.md"), []byte("hi\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	runGitForCoordTest(t, repo, "add", "README.md")
	runGitForCoordTest(t, repo, "commit", "-q", "-m", "init")
	return daemon.CanonicalizeLocalPath(repo)
}

func newCoordPause(t *testing.T, point string) *coordPauseRoute {
	t.Helper()
	route := &coordPauseRoute{
		target:  point,
		hit:     make(chan struct{}),
		release: make(chan struct{}),
	}
	restore, err := pausepoint.InProcess(route)
	if err != nil {
		t.Fatalf("pausepoint.InProcess: %v", err)
	}
	t.Cleanup(restore)
	return route
}

func TestCheckoutKeyMergePreservesBothPathsForConflictsAndCovers(t *testing.T) {
	dir := daemon.CanonicalizeLocalPath(t.TempDir())
	if err := daemon.VerifyCheckoutKeyMergeCoversBothPaths(
		filepath.Join(dir, "wt-a"),
		filepath.Join(dir, "wt-b"),
		filepath.Join(dir, "wt-c"),
		filepath.Join(dir, "repo"),
	); err != nil {
		t.Fatal(err)
	}
}

func TestCheckFinishedCheckoutChecksHoldsLeftoverBeforeMissingPath(t *testing.T) {
	dir := t.TempDir()
	h := daemon.NewCheckoutCoordHarness(t, dir)
	missingPath := filepath.Join(dir, "missing-wt")
	row := store.SavedCheckout{
		Generation: "gen-missing-leftover",
		MainRepo:   filepath.Join(dir, "repo"),
		Path:       missingPath,
		Branch:     "feat-leftover",
		Ref:        "refs/attn/saved/gen-missing-leftover",
		Phase:      store.SavedCheckoutSaving,
	}
	if err := h.BeginSavingAndClaimLeftover(row); err != nil {
		t.Fatalf("BeginSavingAndClaimLeftover: %v", err)
	}

	unfinished, err := h.CheckFinishedCheckout(missingPath, false)
	if !unfinished || err == nil || !strings.Contains(err.Error(), "settling") {
		t.Fatalf("CheckFinishedCheckout(missing path with held leftover) = (%v, %v); want settling unfinished error", unfinished, err)
	}

	h.SettleLeftover(row.Generation)
	if _, err := h.CheckFinishedCheckout(missingPath, false); err != nil {
		t.Fatalf("CheckFinishedCheckout(missing path after leftover settled) = %v; want nil", err)
	}
}

func TestRemoveAutomationRunWorktreeAcquiresCheckoutLease(t *testing.T) {
	repo := initRepoForCoordTest(t)
	wtPath := filepath.Join(filepath.Dir(repo), "auto-wt")
	runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "auto/clean", wtPath)
	wtPath = daemon.CanonicalizeLocalPath(wtPath)

	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	locJSON, err := json.Marshal(automation.ResolvedLocation{
		Type:           "worktree",
		MainRepository: repo,
		Worktree:       wtPath,
	})
	if err != nil {
		t.Fatal(err)
	}
	run := store.AutomationRun{
		ID:                   "run-lease-test",
		State:                "completed",
		ResolvedLocationJSON: string(locJSON),
	}

	releaseHeld, err := h.AcquireCreatingLease(context.Background(), wtPath, repo, "auto/clean")
	if err != nil {
		t.Fatal(err)
	}

	pause := newCoordPause(t, pausepoint.WorktreeClaimAwaited)
	done := make(chan error, 1)
	go func() {
		done <- h.RemoveAutomationRunWorktree(run)
	}()

	<-pause.hit
	if _, statErr := os.Stat(wtPath); statErr != nil {
		t.Fatalf("automation retention deleted %s while exclusive lease was held: %v", wtPath, statErr)
	}
	releaseHeld()
	close(pause.release)

	if err := <-done; err != nil {
		t.Fatalf("RemoveAutomationRunWorktree after lease release: %v", err)
	}
	if _, statErr := os.Stat(wtPath); !errors.Is(statErr, os.ErrNotExist) {
		t.Fatalf("expected %s removed after lease release, stat err = %v", wtPath, statErr)
	}
}

func TestDoDeleteWorktreeProtectedRevalidatesAfterExpandWait(t *testing.T) {
	t.Run("deleted-during-expand-wait", func(t *testing.T) {
		repo := initRepoForCoordTest(t)
		wtPath := filepath.Join(filepath.Dir(repo), "expand-deleted-wt")
		runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "feat/expand-deleted", wtPath)
		wtPath = daemon.CanonicalizeLocalPath(wtPath)

		h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
		profileID := h.DefaultProfileID(t)

		releaseBranch, err := h.AcquireCreatingLease(context.Background(), filepath.Join(filepath.Dir(repo), "other-path"), repo, "feat/expand-deleted")
		if err != nil {
			t.Fatal(err)
		}

		pause := newCoordPause(t, pausepoint.WorktreeClaimAwaited)
		done := make(chan error, 1)
		go func() {
			_, err := h.DeleteWorktree(wtPath, profileID)
			done <- err
		}()

		<-pause.hit
		runGitForCoordTest(t, repo, "worktree", "remove", "--force", wtPath)
		releaseBranch()
		close(pause.release)

		if err := <-done; err != nil {
			t.Fatalf("DeleteWorktree after worktree removed during expand wait = %v; want nil", err)
		}
	})

	t.Run("session-arrived-during-expand-wait", func(t *testing.T) {
		repo := initRepoForCoordTest(t)
		wtPath := filepath.Join(filepath.Dir(repo), "expand-wt")
		runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "feat/expand-race", wtPath)
		wtPath = daemon.CanonicalizeLocalPath(wtPath)

		h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
		profileID := h.DefaultProfileID(t)

		releaseBranch, err := h.AcquireCreatingLease(context.Background(), filepath.Join(filepath.Dir(repo), "other-path"), repo, "feat/expand-race")
		if err != nil {
			t.Fatal(err)
		}

		pause := newCoordPause(t, pausepoint.WorktreeClaimAwaited)
		type delResult struct {
			inUse bool
			err   error
		}
		done := make(chan delResult, 1)
		go func() {
			inUse, err := h.DeleteWorktree(wtPath, profileID)
			done <- delResult{inUse: inUse, err: err}
		}()

		<-pause.hit
		h.AddSession(&protocol.Session{
			ID:        "sess-arrived-during-expand",
			Label:     "arrived",
			Agent:     "codex",
			Directory: wtPath,
			ProfileID: profileID,
			State:     protocol.SessionStateWorking,
		})
		releaseBranch()
		close(pause.release)

		res := <-done
		if !res.inUse {
			t.Fatalf("DeleteWorktree after expand-wait session arrival = %v; want in-use failure", res.err)
		}
		if _, statErr := os.Stat(wtPath); statErr != nil {
			t.Fatalf("worktree %s was deleted despite session arriving during expand wait: %v", wtPath, statErr)
		}
	})
}

func TestRemoveDroppedLaunchWorktreeAcquiresLeaseBeforeInspectingDisk(t *testing.T) {
	repo := initRepoForCoordTest(t)
	wtPath := filepath.Join(filepath.Dir(repo), "dropped-launch-wt")
	runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "feat/dropped-launch", wtPath)
	wtPath = daemon.CanonicalizeLocalPath(wtPath)

	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	profileID := h.DefaultProfileID(t)
	if err := h.WriteDelegationOwner(wtPath, "launch-drop-id"); err != nil {
		t.Fatal(err)
	}

	releaseHeld, err := h.AcquireCreatingLease(context.Background(), wtPath, repo, "feat/dropped-launch")
	if err != nil {
		t.Fatal(err)
	}

	pause := newCoordPause(t, pausepoint.WorktreeClaimAwaited)
	done := make(chan struct{})
	go func() {
		defer close(done)
		h.RemoveDroppedLaunchWorktree("launch-drop-id", repo, wtPath, "feat/dropped-launch")
	}()

	<-pause.hit
	h.AddSession(&protocol.Session{
		ID:        "sess-took-worktree-under-lease",
		Label:     "took-wt",
		Agent:     "codex",
		Directory: wtPath,
		ProfileID: profileID,
		State:     protocol.SessionStateWorking,
	})
	releaseHeld()
	close(pause.release)
	<-done

	if _, statErr := os.Stat(wtPath); statErr != nil {
		t.Fatalf("dropped launch deleted %s even though lease wait observed a new session: %v", wtPath, statErr)
	}
}
