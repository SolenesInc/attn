package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTheWorktreeSurfaceNamesEachMergedSignal(t *testing.T) {
	pulls := newMergedPullRequests(t)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := sweepRepoOnGitHub(t)
	ancestor := createWorktree(t, app, shop, "feat-ancestor")
	tree := createWorktree(t, app, shop, "feat-tree")
	commitFile(t, tree, "shared.txt", "shared\n")
	if err := os.WriteFile(filepath.Join(shop, "shared.txt"), []byte("shared\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	runGit(t, shop, "add", "shared.txt")
	runGit(t, shop, "commit", "-m", "the same change, landed on main")
	pr := createWorktree(t, app, shop, "feat-pr")
	prHead := commitFile(t, pr, "pr.txt", "pr\n")
	unmerged := createWorktree(t, app, shop, "feat-unmerged")
	commitFile(t, unmerged, "only-here.txt", "only here\n")
	rebased, squashed, partly := createWorktree(t, app, shop, "feat-rebased"), createWorktree(t, app, shop, "feat-squashed"), createWorktree(t, app, shop, "feat-partly")
	for _, path := range []string{rebased, squashed, partly} {
		commitFile(t, path, filepath.Base(path)+"-1.txt", "one\n")
		commitFile(t, path, filepath.Base(path)+"-2.txt", "two\n")
	}
	runGit(t, shop, "cherry-pick", "feat-partly~1")
	runGit(t, shop, "merge", "--squash", "feat-squashed")
	runGit(t, shop, "commit", "-m", "squashed")
	runGit(t, shop, "cherry-pick", "feat-rebased~1", "feat-rebased")
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", "main")
	pulls.list(mergedPullRequest{Number: 7, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-pr", SHA: prHead}, Base: ref{Ref: "main"}})
	for _, path := range []string{ancestor, tree, pr, rebased, squashed, partly, unmerged} {
		sweepDirty(t, path)
	}

	refreshWorktrees(t, cli)
	close(pulls.awaitSweepAsking(t))
	for path, want := range map[string]string{ancestor: "ancestor", tree: "tree", pr: "pull_request", rebased: "patch", squashed: "patch", partly: "", unmerged: ""} {
		observed := sweepAwaitState(app, path, func(wt protocol.Worktree) bool { return wt.ObservedAt != nil })
		if got := protocol.Deref(observed.MergedSignal); got != want {
			t.Errorf("%s reads as merged by %q; want %q", filepath.Base(path), got, want)
		}
	}
}

func TestTheSweepKeepsEachWorktreeItMustAndSaysWhy(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")

	pinned := createWorktree(t, app, shop, "feat-pinned")
	live := createWorktree(t, app, shop, "feat-live")
	session := w.Spawn(app, fakeagent.Codex, live)
	dirty := createWorktree(t, app, shop, "feat-dirty")
	sweepDirty(t, dirty)
	stashed := createWorktree(t, app, shop, "feat-stashed")
	if err := os.WriteFile(filepath.Join(stashed, "README.md"), []byte("changed\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	runGit(t, stashed, "stash", "push", "-m", "keep me")
	detached := createWorktree(t, app, shop, "feat-detached")
	commitFile(t, detached, "detached.txt", "detached\n")
	runGit(t, detached, "checkout", "--detach", "HEAD")
	sweepKeep(t, cli, pinned, true)
	sweepAwaitState(app, pinned, func(wt protocol.Worktree) bool { return protocol.Deref(wt.SweepStatus) == "pinned" })
	cached := createWorktree(t, app, shop, "feat-cached")
	if err := os.WriteFile(filepath.Join(shop, ".git", "info", "exclude"), []byte("node_modules/\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	flagged := createWorktree(t, app, shop, "feat-flagged")
	runGit(t, flagged, "update-index", "--skip-worktree", "README.md")
	if err := os.MkdirAll(filepath.Join(cached, "node_modules"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(cached, "node_modules", "index.js"), []byte("module.exports = 1\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	refreshWorktrees(t, cli)
	for _, row := range []struct {
		path, status, reason string
	}{
		{live, "kept_live_session", session},
		{dirty, "kept_dirty", "1 unfinished change"},
		{detached, "kept_detached", "on no branch"},
		{cached, "kept_unsaveable", "ignored"},
		{flagged, "kept_unsaveable", "skip-worktree"},
	} {
		kept := sweepAwaitState(app, row.path, func(wt protocol.Worktree) bool { return wt.SweepStatus != nil })
		if protocol.Deref(kept.SweepStatus) != row.status || !strings.Contains(protocol.Deref(kept.SweepReason), row.reason) {
			t.Errorf("the sweep decided %s is %s (%s); want %s naming %q", filepath.Base(row.path), protocol.Deref(kept.SweepStatus), protocol.Deref(kept.SweepReason), row.status, row.reason)
		}
	}
	if swept := sweepAwaitSwept(app, stashed); swept.Action != "removed" || !strings.Contains(runGit(t, shop, "stash", "list"), "keep me") {
		t.Errorf("the sweep recorded %s for a worktree with a stash; want it removed and the stash still in the repository", swept.Action)
	}
	if listed := sweepListed(t, cli, shop, pinned); !protocol.Deref(listed.Pinned) || protocol.Deref(listed.SweepStatus) != "pinned" || !strings.Contains(protocol.Deref(listed.SweepReason), "kept forever") {
		t.Errorf("after the sweep the pinned worktree reads %+v; want it still pinned", listed)
	}

	sweepKeep(t, cli, pinned, false)
	refreshWorktrees(t, cli)
	swept := sweepAwaitSwept(app, pinned)
	if swept.Action != "removed" {
		t.Errorf("once unpinned the sweep recorded %s for the worktree; want it removed", swept.Action)
	}
	for _, path := range []string{live, dirty, detached, cached, flagged} {
		if _, err := os.Stat(path); err != nil {
			t.Errorf("the sweep removed %s, which it had to keep: %v", filepath.Base(path), err)
		}
	}
	if log, err := cli.WorktreeSweepLog(shop, 20); err != nil || slices.Contains(sweptPaths(log.Entries), cached) || slices.Contains(sweptPaths(log.Entries), flagged) {
		t.Errorf("the sweep log = %+v, %v; want nothing about the worktrees it keeps because it cannot save them", log, err)
	}
}

func TestTheSweepReclaimsWhatNoSessionHolds(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	pruned := w.PassesOf(pausepoint.NativeBuildCachePruned)
	shop := newRepo(t, "shop")
	reclaimed := createWorktree(t, app, shop, "feat-reclaimed")
	held := createWorktree(t, app, shop, "feat-held")
	session := w.Spawn(app, fakeagent.Codex, held)
	locked := createWorktree(t, app, shop, "feat-locked")
	runGit(t, shop, "worktree", "lock", locked)
	removedByGit := createWorktree(t, app, shop, "feat-removed-by-git")
	runGit(t, shop, "worktree", "remove", removedByGit)
	buildCaches := filepath.Join(w.Dir, "toolhome", ".cargo", "attn-native-build")
	for _, checkout := range []string{shop, reclaimed, held, locked, removedByGit} {
		sweepNativeBuildCache(t, buildCaches, checkout)
	}
	setSetting(t, app, "worktree_sweep_enabled", "false")

	refreshWorktrees(t, cli)
	for _, row := range []struct{ path, status, reason string }{
		{reclaimed, "scheduled", "the sweep is off"},
		{held, "kept_live_session", session},
		{locked, "kept_in_use", "locked"},
	} {
		kept := sweepAwaitState(app, row.path, func(wt protocol.Worktree) bool { return wt.SweepReason != nil })
		if protocol.Deref(kept.SweepStatus) != row.status || !strings.Contains(protocol.Deref(kept.SweepReason), row.reason) {
			t.Errorf("with the sweep off %s reads %s (%s); want %q naming %q", filepath.Base(row.path), protocol.Deref(kept.SweepStatus), protocol.Deref(kept.SweepReason), row.status, row.reason)
		}
	}

	setSetting(t, app, "worktree_sweep_enabled", "true")
	refreshWorktrees(t, cli)
	swept := sweepAwaitSwept(app, reclaimed)
	if swept.Action != "removed" || !strings.Contains(protocol.Deref(swept.Reason), "merged") {
		t.Errorf("the sweep recorded %s (%s); want the worktree removed as merged", swept.Action, protocol.Deref(swept.Reason))
	}
	if _, err := os.Stat(reclaimed); !os.IsNotExist(err) {
		t.Errorf("the reclaimed worktree is still on disk: %v", err)
	}
	for _, path := range []string{held, locked} {
		if _, err := os.Stat(path); err != nil {
			t.Errorf("the sweep removed %s: %v", filepath.Base(path), err)
		}
	}
	if log, err := cli.WorktreeSweepLog(shop, 10); err != nil || !slices.Equal(sweptPaths(log.Entries), []string{reclaimed}) {
		t.Errorf("the sweep log = %+v, %v; want only the reclaimed worktree", log, err)
	}
	if listed := sweepListed(t, cli, shop, held); protocol.Deref(listed.SweepStatus) != "kept_live_session" || !strings.Contains(protocol.Deref(listed.SweepReason), session) {
		t.Errorf("the held worktree reads %+v; want it kept for %s", listed, session)
	}
	for reclaimedCache := filepath.Join(buildCaches, reclaimed); ; {
		if _, err := os.Stat(reclaimedCache); err != nil {
			break
		}
		select {
		case <-pruned:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("no native build cache prune removed %s within %s of the sweep reclaiming its checkout", reclaimedCache, fakeagent.HangGuard)
		}
	}
	for _, checkout := range []string{reclaimed, removedByGit} {
		if _, err := os.Stat(filepath.Join(buildCaches, checkout)); !os.IsNotExist(err) {
			t.Errorf("the native build cache of %s, which is gone, is still on disk: %v", filepath.Base(checkout), err)
		}
	}
	for _, checkout := range []string{shop, held, locked} {
		if _, err := os.Stat(filepath.Join(buildCaches, checkout, "native", "debug", "libattn.rlib")); err != nil {
			t.Errorf("the native build cache of %s, which is still checked out, was touched: %v", filepath.Base(checkout), err)
		}
	}
}

func sweepNativeBuildCache(t *testing.T, root, checkout string) {
	t.Helper()
	debug := filepath.Join(root, checkout, "native", "debug")
	if err := os.MkdirAll(debug, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(debug, "libattn.rlib"), []byte("built\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestTheWorktreeListFollowsGit(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		shop := newRepo(t, "shop")
		createWorktree(t, app, shop, "feat-known")
		nested := filepath.Join(shop, ".claude", "worktrees", "agent-1")
		runGit(t, shop, "worktree", "add", "-b", "agent/one", nested)

		refreshWorktrees(t, cli)
		if adopted := sweepAwaitState(app, nested, func(protocol.Worktree) bool { return true }); adopted.Branch != "agent/one" || adopted.MainRepo != shop {
			t.Errorf("the worktree git added under .claude/worktrees reads %+v; want branch agent/one of %s", adopted, shop)
		}

		runGit(t, shop, "worktree", "remove", nested)
		refreshWorktrees(t, cli)
		w.settle()
		if listed, err := cli.WorktreeList(shop, 0); err != nil || slices.Contains(worktreeCreatePaths(listed.Worktrees), nested) {
			t.Errorf("the worktree list after git removed it = %+v, %v; want it gone", listed, err)
		}
	})
}

func TestAWorktreeIsScheduledForTheEndOfItsIdleWindow(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	shop := newRepo(t, "shop")
	path := createWorktree(t, app, shop, "feat-done")
	created := sweepCreatedAt(t, w.Client(), shop, path)

	for _, row := range []struct {
		idleDays, setting string
		days              int
	}{
		{"", "", 7},
		{"3", "", 3},
		{"not a number", "", 7},
		{"", "5", 5},
		{"2", "5", 2},
		{"not a number", "5", 5},
	} {
		t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", row.idleDays)
		w.settle()
		w.restart()
		app := w.App()
		if row.setting != "" {
			setSetting(t, app, "worktree_cleanup_idle_days", row.setting)
		}
		refreshWorktrees(t, w.Client())
		scheduled := sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
			return strings.Contains(protocol.Deref(wt.SweepReason), fmt.Sprintf("the idle window is %d days", row.days))
		})
		want := created.Add(time.Duration(row.days) * 24 * time.Hour)
		at, err := time.Parse(time.RFC3339, protocol.Deref(scheduled.SweepAt))
		if protocol.Deref(scheduled.SweepStatus) != "scheduled" || err != nil || at.Before(want) || at.After(want.Add(time.Minute)) {
			t.Errorf("with ATTN_WORKTREE_SWEEP_IDLE_DAYS=%q and worktree_cleanup_idle_days=%q the worktree reads %s at %s (%s); want scheduled for %s",
				row.idleDays, row.setting, protocol.Deref(scheduled.SweepStatus), protocol.Deref(scheduled.SweepAt), protocol.Deref(scheduled.SweepReason), want.Format(time.RFC3339))
		}
	}
}

func TestTheSweepActsOnlyOnARepositoryItCouldList(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	path := createWorktree(t, app, shop, "feat-work")
	setSetting(t, app, "worktree_sweep_enabled", "false")
	refreshWorktrees(t, cli)
	sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
		return strings.Contains(protocol.Deref(wt.SweepReason), "the sweep is off")
	})
	setSetting(t, app, "worktree_sweep_enabled", "true")
	commitFile(t, path, "new-work.txt", "not on any branch yet\n")
	if err := os.Rename(filepath.Join(shop, ".git"), filepath.Join(shop, ".git-gone")); err != nil {
		t.Fatal(err)
	}

	refreshWorktrees(t, cli)
	undecided := sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
		return strings.Contains(protocol.Deref(wt.SweepReason), "could not be listed")
	})
	if undecided.SweepStatus != nil {
		t.Errorf("the worktree reads %s (%s); want it undecided", protocol.Deref(undecided.SweepStatus), protocol.Deref(undecided.SweepReason))
	}
	w.awaitJobsSettled()
	if _, err := os.Stat(filepath.Join(path, "new-work.txt")); err != nil {
		t.Errorf("the work in the worktree is gone: %v", err)
	}
}

func TestTheWorktreeSurfaceNeverPutsNullWhereTheAppExpectsAnArray(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	list := testworld.Request(app, protocol.WorktreeListMessage{Cmd: protocol.CmdWorktreeList, RequestID: protocol.Ptr("list")},
		protocol.EventWorktreeListResult, func(json.RawMessage) bool { return true })
	log := testworld.Request(app, protocol.WorktreeSweepLogMessage{Cmd: protocol.CmdWorktreeSweepLog, RequestID: protocol.Ptr("log")},
		protocol.EventWorktreeSweepLogResult, func(json.RawMessage) bool { return true })
	for _, want := range []struct {
		frame json.RawMessage
		field string
	}{
		{list, `"worktrees":[]`},
		{list, `"repositories":[]`},
		{log, `"entries":[]`},
	} {
		if !strings.Contains(string(want.frame), want.field) {
			t.Errorf("the app received %s; want %s in it", want.frame, want.field)
		}
	}
}

func sweepRepoOnGitHub(t *testing.T) string {
	t.Helper()
	shop := newRepo(t, "shop")
	runGit(t, shop, "remote", "add", "origin", "https://github.test/acme/shop.git")
	return shop
}

func sweepDirty(t *testing.T, path string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(path, "wip.txt"), []byte("wip\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func sweepKeep(t *testing.T, cli *client.Client, path string, keep bool) {
	t.Helper()
	if _, err := cli.WorktreeKeep(path, keep); err != nil {
		t.Fatalf("keep %s = %v: %v", path, keep, err)
	}
}

func sweepAwaitState(app *testworld.Peer, path string, match func(protocol.Worktree) bool) protocol.Worktree {
	app.T.Helper()
	return testworld.Await(app, protocol.EventWorktreeStateChanged, func(e protocol.WebSocketEvent) bool {
		return len(e.Worktrees) == 1 && e.Worktrees[0].Path == path && match(e.Worktrees[0])
	}).Worktrees[0]
}

func sweepAwaitSwept(app *testworld.Peer, path string) protocol.WorktreeSweepEntry {
	app.T.Helper()
	return *testworld.Await(app, protocol.EventWorktreeSwept, func(e protocol.WebSocketEvent) bool {
		return e.SweepEntry != nil && e.SweepEntry.Path == path
	}).SweepEntry
}

func sweepListed(t *testing.T, cli *client.Client, repo, path string) protocol.Worktree {
	t.Helper()
	listed, err := cli.WorktreeList(repo, 0)
	if err != nil {
		t.Fatal(err)
	}
	for _, wt := range listed.Worktrees {
		if wt.Path == path {
			return wt
		}
	}
	t.Fatalf("%s is not in the worktree list %+v", path, listed.Worktrees)
	return protocol.Worktree{}
}

func sweepCreatedAt(t *testing.T, cli *client.Client, repo, path string) time.Time {
	t.Helper()
	at, err := time.Parse(time.RFC3339, protocol.Deref(sweepListed(t, cli, repo, path).CreatedAt))
	if err != nil {
		t.Fatal(err)
	}
	return at
}

func TestRemovingASeedsWorktreeNotesItOnTheSeed(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	caller := w.Spawn(app, fakeagent.Codex, shop)
	dispatch := func(text, branch string) *protocol.DelegateResult {
		request := delegateFrom(caller, shop, text, fakeagent.Codex)
		request.Label = protocol.Ptr(branch)
		request.Checkout = delegateNewWorktree(branch, "main")
		delegated, err := cli.Delegate(request)
		if err != nil {
			t.Fatalf("dispatching %q: %v", text, err)
		}
		return delegated
	}
	finished := dispatch("Finish the checkout", "feat/finished")
	open := dispatch("Keep the ledger going", "feat/open")
	if _, err := cli.SeedTransition(finished.SessionID, finished.SeedID, "harvest", "done", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatalf("harvesting %s: %v", finished.SeedID, err)
	}
	for _, delegated := range []*protocol.DelegateResult{finished, open} {
		if _, err := cli.AgentClose(string(delegated.SessionID), protocol.SessionID(caller), "done for now"); err != nil {
			t.Fatalf("closing %s: %v", delegated.SessionID, err)
		}
	}

	if err := cli.DeleteWorktree(open.Directory); err != nil {
		t.Fatalf("deleting the open seed's worktree by hand: %v", err)
	}
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, finished.Directory); swept.Action != "removed" {
		t.Errorf("the sweep recorded %s for the harvested seed's worktree; want it removed", swept.Action)
	}
	w.awaitJobsSettled()
	log, err := cli.WorktreeSweepLog(shop, 10)
	if err != nil || len(log.Entries) != 2 || log.Entries[1].Path != open.Directory || log.Entries[1].Action != "deleted" {
		t.Errorf("the sweep log = %+v, %v; want the sweep's removal on top of the deletion by hand", log, err)
	}
	w.awaitJobsSettled()
	for _, row := range []struct {
		delegated *protocol.DelegateResult
		branch    string
		action    string
	}{
		{finished, "feat/finished", "attn removed the worktree"},
		{open, "feat/open", "attn deleted the worktree"},
	} {
		notes, err := cli.SeedNotes("", row.delegated.SeedID, client.SeedNotesQuery{Limit: 20})
		if err != nil {
			t.Fatal(err)
		}
		var note string
		for _, n := range notes.Notes {
			if strings.Contains(n.Body, row.action) {
				note = n.Body
			}
		}
		for _, want := range []string{row.action, row.delegated.Directory, row.branch, shop} {
			if !strings.Contains(note, want) {
				t.Errorf("seed %s holds no note naming %q; its notes are %+v", row.delegated.SeedID, want, notes.Notes)
			}
		}
	}
}

func TestTheSweepForgetsARepositoryWhoseFolderIsGoneUntilAttnMakesAWorktreeThere(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setAnalyticsEnabled(app, "true")
		shop := newRepo(t, "shop")
		path := createWorktree(t, app, shop, "feat-work")
		replaced := createWorktree(t, app, shop, "feat-replaced")
		sweepKeep(t, cli, path, true)
		sweepKeep(t, cli, replaced, true)
		away := shop + "-unmounted"
		if err := os.Rename(shop, away); err != nil {
			t.Fatal(err)
		}
		refreshWorktrees(t, cli)
		w.settle()

		if listed, err := cli.WorktreeList(shop, 0); err != nil || len(listed.Worktrees) != 0 {
			t.Errorf("the missing repository's worktrees are still listed: %+v, %v", listed, err)
		}
		log, err := cli.WorktreeSweepLog(shop, 0)
		if err != nil {
			t.Fatal(err)
		}
		forgotten := map[string]string{}
		for _, entry := range log.Entries {
			if entry.Action == "forgotten" {
				forgotten[entry.Path] = protocol.Deref(entry.Reason)
			}
		}
		for _, want := range []string{shop, path} {
			if !strings.Contains(forgotten[want], "repository folder is gone") {
				t.Errorf("the sweep log has no forgotten entry for %s that says why: %+v", want, log.Entries)
			}
		}
		failedGit := func() int {
			failed := 0
			for _, record := range mirroredRecords(t, app, "git.operation.finished") {
				if strings.Contains(string(record.Props), `"status":"failed"`) {
					failed++
				}
			}
			return failed
		}
		refreshWorktrees(t, cli)
		w.settle()
		if failed := failedGit(); failed != 0 {
			t.Errorf("the sweep ran git in the missing repository %d times", failed)
		}

		if err := os.Rename(away, shop); err != nil {
			t.Fatal(err)
		}
		runGit(t, shop, "worktree", "remove", "--force", replaced)
		runGit(t, shop, "branch", "-D", "feat-replaced")
		refreshWorktrees(t, cli)
		w.settle()
		if listed, err := cli.WorktreeList(shop, 0); err != nil || len(listed.Worktrees) != 0 {
			t.Errorf("the forgotten repository was swept before attn made a worktree there: %+v, %v", listed, err)
		}
		if recreated := createWorktree(t, app, shop, "feat-replaced"); recreated != replaced {
			t.Fatalf("recreated the worktree at %s, want %s", recreated, replaced)
		}
		again := createWorktree(t, app, shop, "again")
		refreshWorktrees(t, cli)
		w.settle()
		listed, err := cli.WorktreeList(shop, 0)
		if err != nil {
			t.Fatal(err)
		}
		if paths := worktreeCreatePaths(listed.Worktrees); !slices.Contains(paths, path) || !slices.Contains(paths, again) {
			t.Errorf("after a new worktree the sweep lists %v, want %s rediscovered beside %s", paths, path, again)
		}
		if kept := sweepListed(t, cli, shop, path); !protocol.Deref(kept.Pinned) || protocol.Deref(kept.SweepStatus) != "pinned" {
			t.Errorf("the worktree kept before its repository went missing came back as %+v; want it still kept", kept)
		}
		if fresh := sweepListed(t, cli, shop, replaced); protocol.Deref(fresh.Pinned) {
			t.Errorf("a new worktree at the path of a kept one that was removed came back kept: %+v", fresh)
		}
	})
}
