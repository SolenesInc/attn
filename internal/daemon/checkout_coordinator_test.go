package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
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

func TestCheckoutKeyMergeSwapPreservesBothPaths(t *testing.T) {
	dir := daemon.CanonicalizeLocalPath(t.TempDir())
	if err := daemon.VerifyCheckoutKeyMergeSwapPreservesBothPaths(
		filepath.Join(dir, "wt-a"),
		filepath.Join(dir, "wt-b"),
		filepath.Join(dir, "repo"),
	); err != nil {
		t.Fatal(err)
	}
}

func TestRunCheckoutMutationRefusesWithoutExclusiveLease(t *testing.T) {
	dir := daemon.CanonicalizeLocalPath(t.TempDir())
	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	if err := h.VerifyRunCheckoutMutationRequiresExclusiveLease(context.Background(), dir); err != nil {
		t.Fatal(err)
	}
}

func TestCheckoutAcquireSharedConflictsOnMainRepoAndBranchAcrossDistinctPaths(t *testing.T) {
	repo := initRepoForCoordTest(t)
	wtA := filepath.Join(filepath.Dir(repo), "wt-a")
	runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "feat/shared-branch", wtA)
	wtA = daemon.CanonicalizeLocalPath(wtA)
	wtASub := filepath.Join(wtA, "pkg", "sub")
	if err := os.MkdirAll(wtASub, 0o755); err != nil {
		t.Fatal(err)
	}

	detachedPath := filepath.Join(filepath.Dir(repo), "wt-detached")
	runGitForCoordTest(t, repo, "worktree", "add", "-q", "--detach", detachedPath, "HEAD")
	detachedPath = daemon.CanonicalizeLocalPath(detachedPath)

	nonGitDir := daemon.CanonicalizeLocalPath(t.TempDir())

	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	ctx := context.Background()

	if _, gotRepo, gotBranch := h.SharedCheckoutKey(ctx, wtASub); gotRepo != repo || gotBranch != "feat/shared-branch" {
		t.Fatalf("SharedCheckoutKey(worktree subdir) = (%q, %q), want (%q, feat/shared-branch)", gotRepo, gotBranch, repo)
	}
	if _, gotRepo, gotBranch := h.SharedCheckoutKey(ctx, repo); gotRepo != repo || gotBranch != "main" {
		t.Fatalf("SharedCheckoutKey(main repo) = (%q, %q), want (%q, main)", gotRepo, gotBranch, repo)
	}
	if _, gotRepo, gotBranch := h.SharedCheckoutKey(ctx, detachedPath); gotRepo != "" || gotBranch != "" {
		t.Fatalf("SharedCheckoutKey(detached) = (%q, %q), want empty", gotRepo, gotBranch)
	}
	if _, gotRepo, gotBranch := h.SharedCheckoutKey(ctx, nonGitDir); gotRepo != "" || gotBranch != "" {
		t.Fatalf("SharedCheckoutKey(non-git) = (%q, %q), want empty", gotRepo, gotBranch)
	}

	otherPath := filepath.Join(filepath.Dir(repo), "wt-other-path")

	t.Run("refuses-on-removing-same-branch-at-distinct-path", func(t *testing.T) {
		releaseRemoving, err := h.AcquireExclusiveLease(ctx, otherPath, repo, "feat/shared-branch", "removing")
		if err != nil {
			t.Fatal(err)
		}
		defer releaseRemoving()

		releaseShared, unfinished, err := h.AcquireSharedForDir(ctx, wtASub)
		if releaseShared != nil {
			releaseShared()
		}
		if !unfinished || err == nil || !strings.Contains(err.Error(), "removing") {
			t.Fatalf("AcquireSharedForDir while removing same branch at distinct path = (unfinished=%v, err=%v), want removing error", unfinished, err)
		}

		unrelatedRelease, _, err := h.AcquireSharedForDir(ctx, repo)
		if err != nil {
			t.Fatalf("AcquireSharedForDir on unrelated branch main failed: %v", err)
		}
		unrelatedRelease()
	})

	t.Run("refuses-on-settling-save-same-branch-at-distinct-path", func(t *testing.T) {
		releaseSettling, err := h.AcquireExclusiveLease(ctx, otherPath, repo, "feat/shared-branch", "settling")
		if err != nil {
			t.Fatal(err)
		}
		defer releaseSettling()

		releaseShared, unfinished, err := h.AcquireSharedForDir(ctx, wtA)
		if releaseShared != nil {
			releaseShared()
		}
		if !unfinished || err == nil || !strings.Contains(err.Error(), "settling") {
			t.Fatalf("AcquireSharedForDir while settling save on same branch = (unfinished=%v, err=%v), want settling error", unfinished, err)
		}
	})

	t.Run("waits-for-restoring-same-branch-at-distinct-path", func(t *testing.T) {
		releaseRestoring, err := h.AcquireExclusiveLease(ctx, otherPath, repo, "feat/shared-branch", "restoring")
		if err != nil {
			t.Fatal(err)
		}
		pause := newCoordPause(t, pausepoint.WorktreeReturnAwaited)
		acquired := make(chan func(), 1)
		errCh := make(chan error, 1)
		go func() {
			rel, _, err := h.AcquireSharedForDir(ctx, wtASub)
			if err != nil {
				errCh <- err
				return
			}
			acquired <- rel
		}()

		<-pause.hit
		select {
		case rel := <-acquired:
			rel()
			t.Fatal("AcquireSharedForDir acquired before distinct-path restoring lease released")
		default:
		}
		releaseRestoring()
		close(pause.release)

		select {
		case err := <-errCh:
			t.Fatalf("AcquireSharedForDir failed: %v", err)
		case rel := <-acquired:
			rel()
		case <-time.After(fakeagent.HangGuard):
			t.Fatal("AcquireSharedForDir did not acquire after restoring lease released")
		}
	})

	t.Run("exclusive-waits-for-shared-same-branch-at-distinct-path", func(t *testing.T) {
		releaseShared, _, err := h.AcquireSharedForDir(ctx, wtASub)
		if err != nil {
			t.Fatal(err)
		}
		pause := newCoordPause(t, pausepoint.WorktreeClaimAwaited)
		acquired := make(chan func(), 1)
		errCh := make(chan error, 1)
		go func() {
			rel, err := h.AcquireExclusiveLease(ctx, otherPath, repo, "feat/shared-branch", "creating")
			if err != nil {
				errCh <- err
				return
			}
			acquired <- rel
		}()

		<-pause.hit
		select {
		case rel := <-acquired:
			rel()
			t.Fatal("AcquireExclusiveLease acquired while shared lease held same (mainRepo, branch) at distinct path")
		default:
		}
		releaseShared()
		close(pause.release)

		select {
		case err := <-errCh:
			t.Fatalf("AcquireExclusiveLease failed: %v", err)
		case rel := <-acquired:
			rel()
		case <-time.After(fakeagent.HangGuard):
			t.Fatal("AcquireExclusiveLease did not acquire after shared lease released")
		}
	})
}

func TestCheckoutCoordinatorConcurrentSharedAndExclusiveBranchRace(t *testing.T) {
	dir := daemon.CanonicalizeLocalPath(t.TempDir())
	repo := filepath.Join(dir, "repo")
	pathA := filepath.Join(dir, "wt-a")
	pathB := filepath.Join(dir, "wt-b")
	branch := "feat/concurrent-branch"

	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	ctx := context.Background()

	var activeExclusive atomic.Int32
	var activeShared atomic.Int32
	var wg sync.WaitGroup
	start := make(chan struct{})

	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			for range 20 {
				rel, _, err := h.AcquireSharedForKey(ctx, pathB, repo, branch)
				if err != nil {
					t.Errorf("AcquireSharedForKey: %v", err)
					return
				}
				activeShared.Add(1)
				if activeExclusive.Load() != 0 {
					t.Errorf("shared lease overlapped with active exclusive lease on same (mainRepo, branch)")
				}
				activeShared.Add(-1)
				rel()
			}
		}()
	}

	for range 2 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			for range 20 {
				rel, err := h.AcquireExclusiveLease(ctx, pathA, repo, branch, "creating")
				if err != nil {
					t.Errorf("AcquireExclusiveLease: %v", err)
					return
				}
				if activeExclusive.Add(1) != 1 {
					t.Errorf("two exclusive leases overlapped on same (mainRepo, branch)")
				}
				if activeShared.Load() != 0 {
					t.Errorf("exclusive lease overlapped with active shared lease on same (mainRepo, branch)")
				}
				activeExclusive.Add(-1)
				rel()
			}
		}()
	}

	close(start)
	done := make(chan struct{})
	go func() {
		wg.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("concurrent shared/exclusive branch lease test hung")
	}
}

func TestSharedCheckoutKeyPrefersOnDiskBranchOverStaleStoreAndDetectsCrossPathRemoving(t *testing.T) {
	repo := initRepoForCoordTest(t)
	wtA := filepath.Join(filepath.Dir(repo), "wt-switched")
	wtB := filepath.Join(filepath.Dir(repo), "wt-other-path")
	runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "feat/old", wtA)
	wtA = daemon.CanonicalizeLocalPath(wtA)

	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	ctx := context.Background()
	h.AddWorktreeRow(repo, wtA, "feat/old")

	runGitForCoordTest(t, wtA, "checkout", "-q", "-b", "feat/new")
	_, gotRepo, gotBranch := h.SharedCheckoutKey(ctx, wtA)
	if gotRepo != repo || gotBranch != "feat/new" {
		t.Fatalf("SharedCheckoutKey after on-disk branch switch = (%q, %q), want (%q, %q)", gotRepo, gotBranch, repo, "feat/new")
	}

	releaseRemoving, err := h.AcquireExclusiveLease(ctx, wtB, repo, "feat/new", "removing")
	if err != nil {
		t.Fatal(err)
	}
	defer releaseRemoving()

	if _, _, err := h.AcquireSharedForDir(ctx, wtA); err == nil || !strings.Contains(err.Error(), "removing") {
		t.Fatalf("AcquireShared on switched worktree while removing (repo, feat/new) at distinct path = %v, want removing refusal", err)
	}
	if unfinished, err := h.CheckFinishedCheckout(wtA, true); !unfinished || err == nil || !strings.Contains(err.Error(), "removing") {
		t.Fatalf("CheckFinishedCheckout on switched worktree while removing (repo, feat/new) = (%v, %v), want removing error", unfinished, err)
	}
}

func TestSettleEarlierSavesExpandsLeaseForDifferentBranchGeneration(t *testing.T) {
	repo := initRepoForCoordTest(t)
	wtPath := filepath.Join(filepath.Dir(repo), "wt-stale-gen")
	runGitForCoordTest(t, repo, "worktree", "add", "-q", "-b", "feat/current", wtPath)
	wtPath = daemon.CanonicalizeLocalPath(wtPath)

	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	h.EnsureGardenCollections()
	profileID := h.DefaultProfileID(t)
	h.AddWorktreeRow(repo, wtPath, "feat/current")
	if err := h.BeginSavingRow(store.SavedCheckout{
		Generation: "gen-old-branch",
		MainRepo:   repo,
		Path:       wtPath,
		Branch:     "feat/earlier-branch",
		Ref:        "refs/attn/worktrees/gen-old-branch",
		Phase:      store.SavedCheckoutSaving,
	}); err != nil {
		t.Fatalf("BeginSavingRow: %v", err)
	}

	releaseOther, err := h.AcquireCreatingLease(context.Background(), filepath.Join(filepath.Dir(repo), "other-wt"), repo, "feat/earlier-branch")
	if err != nil {
		t.Fatal(err)
	}

	pause := newCoordPause(t, pausepoint.WorktreeClaimAwaited)
	done := make(chan error, 1)
	go func() {
		_, delErr := h.DeleteWorktree(wtPath, profileID)
		done <- delErr
	}()

	<-pause.hit
	releaseOther()
	close(pause.release)

	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("DeleteWorktree with different-branch earlier save failed: %v", err)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("DeleteWorktree hung waiting on earlier-branch expand")
	}
	if h.SavedCheckoutExists(repo, wtPath, "gen-old-branch") {
		t.Fatal("earlier-branch saved checkout row was not forgotten during settleEarlierSaves")
	}
	if _, statErr := os.Stat(wtPath); !errors.Is(statErr, os.ErrNotExist) {
		t.Fatalf("expected %s removed after DeleteWorktree, stat err = %v", wtPath, statErr)
	}
}
