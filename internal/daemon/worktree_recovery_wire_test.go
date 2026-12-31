package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func listWorktrees(p *testworld.Peer, repo string) protocol.WorktreeListResult {
	p.T.Helper()
	id := uuid.NewString()
	return *testworld.Request(p, protocol.WorktreeListMessage{Cmd: protocol.CmdWorktreeList, MainRepo: protocol.Ptr(repo), RequestID: protocol.Ptr(id)},
		protocol.EventWorktreeListResult, func(e protocol.WebSocketEvent) bool { return protocol.Deref(e.RequestID) == id }).WorktreeListResult
}

func restoreWorktree(p *testworld.Peer, path string) protocol.WorktreeRestoreResult {
	p.T.Helper()
	id := uuid.NewString()
	return testworld.Request(p, protocol.WorktreeRestoreMessage{Cmd: protocol.CmdWorktreeRestore, Path: path, RequestID: protocol.Ptr(id)},
		protocol.EventWorktreeRestoreResult, func(e protocol.WorktreeRestoreResultEvent) bool { return protocol.Deref(e.RequestID) == id }).WorktreeRestoreResult
}

func deleteWorktreeAs(p *testworld.Peer, path, saveChanges string) protocol.DeleteWorktreeResultMessage {
	p.T.Helper()
	id := uuid.NewString()
	msg := protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, RequestID: protocol.Ptr(id), CloseSessions: protocol.Ptr(true)}
	if saveChanges != "" {
		msg.SaveChanges = protocol.Ptr(saveChanges)
	}
	return testworld.Request(p, msg, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == id })
}

func savedAt(list protocol.WorktreeListResult, path string) *protocol.SavedWorktree {
	for i := range list.Saved {
		if list.Saved[i].Path == path {
			return &list.Saved[i]
		}
	}
	return nil
}

func TestEveryProfileSeesASavedWorktreeButOnlyTheProfileThatWorkedThereSeesItsRecoveryAndRestoresIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-saved")
	w.Launched(w.Spawn(app, fakeagent.Codex, path))
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("deleting the clean worktree failed: %s", protocol.Deref(deleted.Error))
	}

	mine := savedAt(listWorktrees(app, repo), path)
	if mine == nil || mine.Phase != protocol.SavedWorktreePhaseSaved || mine.Branch != "feat-saved" || mine.Recovery == nil ||
		!slices.Equal(mine.Recovery.Actions, []protocol.WorktreeRecoveryAction{protocol.WorktreeRecoveryActionRestore, protocol.WorktreeRecoveryActionDiscard}) {
		t.Fatalf("the saved worktree as the profile that worked there lists it = %+v; want saved on feat-saved with restore and discard", mine)
	}
	theirs := savedAt(listWorktrees(side, repo), path)
	if theirs != nil {
		t.Fatalf("the saved worktree as another profile lists it = %+v; want it hidden from another profile", theirs)
	}
	unscoped, err := w.Client().WorktreeList(repo, 0)
	if err != nil {
		t.Fatalf("unscoped worktree list failed: %v", err)
	}
	if listed := savedAt(*unscoped, path); listed == nil || listed.Phase != protocol.SavedWorktreePhaseSaved || listed.Branch != "feat-saved" || listed.Recovery != nil {
		t.Fatalf("the saved worktree in an unscoped CLI list on a multi-profile home = %+v; want saved on feat-saved without profile recovery", listed)
	}

	if refused := restoreWorktree(side, path); refused.Success || refused.ReasonKind != "unauthorized" {
		t.Fatalf("another profile restoring it = %+v; want an unauthorized refusal", refused)
	}
	if _, err := os.Lstat(path); !os.IsNotExist(err) {
		t.Fatalf("the refused restore put it back: %v", err)
	}
	if restored := restoreWorktree(app, path); !restored.Success {
		t.Fatalf("restoring it as the profile that worked there failed: %s", protocol.Deref(restored.Error))
	}
	if _, err := os.Stat(filepath.Join(path, "README.md")); err != nil {
		t.Fatalf("the restored worktree lacks its files: %v", err)
	}
	after := listWorktrees(app, repo)
	if savedAt(after, path) != nil || !slices.Contains(worktreeCreatePaths(after.Worktrees), path) {
		t.Errorf("the list after the restore = %+v; want it among the worktrees and no longer saved", after)
	}
	if again := restoreWorktree(app, path); again.Success || again.ReasonKind != "not_found" {
		t.Errorf("restoring it a second time = %+v; want not_found", again)
	}
}

func TestRestoringASavedWorktreeWaitsForItsBranchToBeFreeAndToStayWhereItWasSaved(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-busy")
	tip := strings.TrimSpace(runGit(t, path, "rev-parse", "HEAD"))
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("deleting the worktree failed: %s", protocol.Deref(deleted.Error))
	}

	elsewhere := filepath.Join(filepath.Dir(repo), "elsewhere")
	runGit(t, repo, "worktree", "add", elsewhere, "feat-busy")
	occupied := restoreWorktree(app, path)
	if occupied.Success || occupied.ReasonKind != "occupied" || protocol.Deref(occupied.OccupiedBy) != elsewhere {
		t.Fatalf("restoring while the branch is checked out elsewhere = %+v; want occupied by %s", occupied, elsewhere)
	}
	runGit(t, repo, "worktree", "remove", elsewhere)

	commitFile(t, repo, "moved.txt", "moved\n")
	runGit(t, repo, "branch", "-f", "feat-busy", "main")
	moved := restoreWorktree(app, path)
	if moved.Success || moved.ReasonKind != "conflict" || !strings.Contains(protocol.Deref(moved.Error), "moved") {
		t.Fatalf("restoring after the branch moved = %+v; want a conflict that says it moved", moved)
	}
	if saved := savedAt(listWorktrees(app, repo), path); saved == nil || saved.Phase != protocol.SavedWorktreePhaseSaved {
		t.Fatalf("the saved worktree after the refused restores = %+v; want it still saved", saved)
	}

	runGit(t, repo, "branch", "-f", "feat-busy", tip)
	if restored := restoreWorktree(app, path); !restored.Success {
		t.Fatalf("restoring once the branch is back failed: %s", protocol.Deref(restored.Error))
	}
}

func TestADirtyWorktreeIsRemovedOnlyWithItsChangesSavedFromAFreshPreviewByTheProfileThatWorkedThere(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-dirty")
	session := w.Spawn(app, fakeagent.Codex, path)
	w.Launched(session)
	write := func(name, body string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(path, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write("staged.txt", "staged\n")
	runGit(t, path, "add", "staged.txt")
	write("staged.txt", "staged, then edited\n")
	write("README.md", "edited\n")
	write("new.txt", "untracked\n")

	first := deleteWorktreeAs(app, path, "")
	if first.Success || first.ReasonKind != "dirty_worktree" || first.Unsaved == nil {
		t.Fatalf("deleting the dirty worktree = %+v; want a dirty refusal with a preview", first)
	}
	var names []string
	for _, file := range first.Unsaved.Files {
		names = append(names, file.Status+" "+file.Path)
	}
	if want := []string{"AM staged.txt", " M README.md", "?? new.txt"}; !slices.Equal(sortedCopy(names), sortedCopy(want)) || first.Unsaved.Bytes == 0 {
		t.Fatalf("the preview = %+v (%v); want %v and their bytes", first.Unsaved, names, want)
	}

	closeSessions(t, app, session)
	if hidden := deleteWorktreeAs(side, path, ""); hidden.Success || hidden.ReasonKind != "kept" || hidden.Unsaved != nil {
		t.Errorf("another profile deleting it = %+v; want it kept without leaking the preview", hidden)
	}
	if forbidden := deleteWorktreeAs(side, path, first.Unsaved.Token); forbidden.Success || forbidden.ReasonKind != "kept" {
		t.Errorf("another profile saving its changes = %+v; want it kept", forbidden)
	}
	onOutpost := testworld.Request(app, protocol.DeleteWorktreeMessage{
		Cmd: protocol.CmdDeleteWorktree, Path: path, Host: protocol.Ptr("outpost"), SaveChanges: protocol.Ptr(first.Unsaved.Token), RequestID: protocol.Ptr("on-outpost"),
	}, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == "on-outpost" })
	if onOutpost.Success || onOutpost.ReasonKind != "kept" || !strings.Contains(protocol.Deref(onOutpost.Error), "on this machine") {
		t.Errorf("saving the changes of a worktree on an outpost = %+v; want it kept, since no profile's work there is known here", onOutpost)
	}

	write("new.txt", "untracked, written after the preview\n")
	stale := deleteWorktreeAs(app, path, first.Unsaved.Token)
	if stale.Success || stale.ReasonKind != "dirty_worktree" || !strings.Contains(protocol.Deref(stale.Error), "not the ones you approved") ||
		stale.Unsaved == nil || stale.Unsaved.Token == first.Unsaved.Token {
		t.Fatalf("deleting with the stale preview = %+v; want a refusal with a new preview", stale)
	}
	if _, err := os.Stat(filepath.Join(path, "new.txt")); err != nil {
		t.Fatalf("the refused delete lost a file: %v", err)
	}
	status := runGit(t, path, "status", "--porcelain")

	if deleted := deleteWorktreeAs(app, path, stale.Unsaved.Token); !deleted.Success {
		t.Fatalf("deleting with the fresh preview failed: %s", protocol.Deref(deleted.Error))
	}
	if _, err := os.Lstat(path); !os.IsNotExist(err) {
		t.Fatalf("the delete left the directory: %v", err)
	}
	log, err := w.Client().WorktreeSweepLog(repo, 0)
	if err != nil || len(log.Entries) == 0 || !strings.Contains(protocol.Deref(log.Entries[0].Reason), "unfinished changes saved to local Git") {
		t.Errorf("the removal log = %+v, %v; want the delete saying its changes were saved", log, err)
	}

	if restored := restoreWorktree(app, path); !restored.Success {
		t.Fatalf("restoring the saved changes failed: %s", protocol.Deref(restored.Error))
	}
	if got := runGit(t, path, "status", "--porcelain"); got != status {
		t.Errorf("the restored worktree's status = %q; want %q as it was saved", got, status)
	}
	if content, err := os.ReadFile(filepath.Join(path, "new.txt")); err != nil || string(content) != "untracked, written after the preview\n" {
		t.Errorf("the restored untracked file = %q, %v", content, err)
	}
	if staged := runGit(t, path, "show", ":staged.txt"); staged != "staged\n" {
		t.Errorf("the restored index holds staged.txt as %q; want what was staged", staged)
	}
}

func sortedCopy(in []string) []string {
	out := slices.Clone(in)
	slices.Sort(out)
	return out
}

func TestTheAppSeesAPreviewReadEachOldWorktreeBeforeItsAnswer(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	old := createWorktree(t, app, repo, "feat-old")
	previewCommit(t, old, 20*24*time.Hour)
	young := createWorktree(t, app, repo, "feat-young")
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	previewAge(t, old, 20*24*time.Hour)

	id := uuid.NewString()
	app.Send(protocol.WorktreeRemovalPreviewMessage{Cmd: protocol.CmdWorktreeRemovalPreview, RequestID: protocol.Ptr(id)})
	progress := testworld.Await(app, protocol.EventWorktreeRemovalPreviewProgress, func(e protocol.WorktreeRemovalPreviewProgressEvent) bool {
		return protocol.Deref(e.RequestID) == id
	}).Progress
	if progress != (protocol.WorktreeRemovalPreviewProgress{Done: 0, Total: 1, Path: old}) {
		t.Errorf("the preview's progress = %+v; want it reading %s, the only worktree old enough to go", progress, old)
	}
	answer := testworld.Await(app, protocol.EventWorktreeRemovalPreviewResult, func(e protocol.WorktreeRemovalPreviewResultEvent) bool {
		return protocol.Deref(e.RequestID) == id
	})
	if !answer.Success || answer.WorktreeRemovalPreview == nil || len(answer.WorktreeRemovalPreview.Decisions) != 2 {
		t.Fatalf("the preview's answer = %+v; want both worktrees decided", answer)
	}
	for _, decision := range answer.WorktreeRemovalPreview.Decisions {
		if decision.Path == young && decision.Action != protocol.WorktreeRemovalActionKeep {
			t.Errorf("the young worktree's decision = %+v; want keep", decision)
		}
	}
}

func discardWorktree(p *testworld.Peer, path, confirm string) protocol.WorktreeDiscardResult {
	p.T.Helper()
	id := uuid.NewString()
	msg := protocol.WorktreeDiscardMessage{Cmd: protocol.CmdWorktreeDiscard, Path: path, RequestID: protocol.Ptr(id)}
	if confirm != "" {
		msg.Confirm = protocol.Ptr(confirm)
	}
	return testworld.Request(p, msg, protocol.EventWorktreeDiscardResult,
		func(e protocol.WorktreeDiscardResultEvent) bool { return protocol.Deref(e.RequestID) == id }).WorktreeDiscardResult
}

func TestDiscardingASavedWorktreeDropsItOnlyForTheLossItsProfileApproved(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-discard")
	w.Launched(w.Spawn(app, fakeagent.Codex, path))
	runGit(t, path, "commit", "--allow-empty", "-m", "only in the save")
	head := strings.TrimSpace(runGit(t, path, "rev-parse", "HEAD"))
	if err := os.WriteFile(filepath.Join(path, "wip.txt"), []byte("wip\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	refused := deleteWorktreeAs(app, path, "")
	if refused.Unsaved == nil {
		t.Fatalf("deleting the dirty worktree = %+v; want a preview", refused)
	}
	if deleted := deleteWorktreeAs(app, path, refused.Unsaved.Token); !deleted.Success {
		t.Fatalf("deleting with its changes saved failed: %s", protocol.Deref(deleted.Error))
	}
	runGit(t, repo, "branch", "-f", "feat-discard", "feat-discard~1")

	if hidden := discardWorktree(side, path, ""); hidden.Success || hidden.ReasonKind != "unauthorized" || hidden.Loss != nil {
		t.Errorf("another profile discarding it = %+v; want it refused without the loss", hidden)
	}
	asked := discardWorktree(app, path, "")
	if asked.Success || asked.ReasonKind != "needs_consent" || asked.Loss == nil {
		t.Fatalf("discarding without consent = %+v; want the loss to approve", asked)
	}
	if len(asked.Loss.Commits) != 1 || asked.Loss.Commits[0].Commit != head || asked.Loss.Commits[0].Subject != "only in the save" {
		t.Errorf("the lost commits = %+v; want only %s, which no branch reaches", asked.Loss.Commits, head)
	}
	if len(asked.Loss.Files) != 1 || asked.Loss.Files[0].Status != "??" || asked.Loss.Files[0].Path != "wip.txt" || asked.Loss.Files[0].Bytes != 4 {
		t.Errorf("the lost files = %+v; want the untracked wip.txt and its 4 bytes", asked.Loss.Files)
	}

	runGit(t, repo, "branch", "kept", head)
	stale := discardWorktree(app, path, asked.Loss.Token)
	if stale.Success || stale.ReasonKind != "needs_consent" || stale.Loss == nil || len(stale.Loss.Commits) != 0 || stale.Loss.Token == asked.Loss.Token {
		t.Fatalf("discarding with consent to a loss that changed = %+v; want a refusal naming the new loss", stale)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved refs after the refused discards = %v; want the save kept", refs)
	}

	if done := discardWorktree(app, path, stale.Loss.Token); !done.Success {
		t.Fatalf("discarding with consent to the current loss failed: %s", protocol.Deref(done.Error))
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved refs after the discard = %v; want none", refs)
	}
	if saved := savedAt(listWorktrees(app, repo), path); saved != nil {
		t.Errorf("the list after the discard still shows %+v", saved)
	}
	runGit(t, repo, "rev-parse", "--verify", "refs/heads/feat-discard")
}

func TestDiscardingASaveWhoseSnapshotIsGoneForgetsItAndLeavesTheRefAlone(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-lost")
	w.Launched(w.Spawn(app, fakeagent.Codex, path))
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("deleting the clean worktree failed: %s", protocol.Deref(deleted.Error))
	}
	refs := savedCheckoutRefs(t, repo)
	if len(refs) != 1 {
		t.Fatalf("saved refs after the delete = %v; want one", refs)
	}
	main := strings.TrimSpace(runGit(t, repo, "rev-parse", "main"))
	runGit(t, repo, "update-ref", refs[0], main)

	if refused := restoreWorktree(app, path); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "attn worktree discard "+path) {
		t.Fatalf("restoring a save whose snapshot is gone = %+v; want a refusal naming discard", refused)
	}
	asked := discardWorktree(app, path, "")
	if asked.ReasonKind != "needs_consent" || asked.Loss == nil || len(asked.Loss.Commits)+len(asked.Loss.Files) != 0 {
		t.Fatalf("discarding without consent = %+v; want an empty loss to approve", asked)
	}
	if done := discardWorktree(app, path, asked.Loss.Token); !done.Success {
		t.Fatalf("discarding with consent failed: %s", protocol.Deref(done.Error))
	}
	if saved := savedAt(listWorktrees(app, repo), path); saved != nil {
		t.Errorf("the list after the discard still shows %+v", saved)
	}
	if got := strings.TrimSpace(runGit(t, repo, "rev-parse", refs[0])); got != main {
		t.Errorf("%s after the discard = %s; want it left at %s", refs[0], got, main)
	}
}

func TestASaveRecordsTheBranchTheWorktreeHasCheckedOut(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-made")
	runGit(t, path, "checkout", "-b", "feat-switched")
	commitFile(t, path, "committed.txt", "committed\n")
	writeFile(t, filepath.Join(path, "unfinished.txt"), "unfinished\n")

	preview := deleteWorktreeAs(app, path, "")
	if preview.Unsaved == nil {
		t.Fatalf("deleting the dirty worktree = %+v; want a preview", preview)
	}
	begun := w.PauseAt(pausepoint.SavedCheckoutBegun)
	id := uuid.NewString()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, SaveChanges: protocol.Ptr(preview.Unsaved.Token), RequestID: protocol.Ptr(id)})
	begun.Await()
	runGit(t, path, "checkout", "-b", "feat-meanwhile")
	begun.Release()
	raced := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == id })
	if raced.Success || raced.ReasonKind != "kept" || savedAt(listWorktrees(app, repo), path) != nil {
		t.Fatalf("deleting while the branch was switched under the save = %+v; want it kept and nothing saved", raced)
	}

	runGit(t, path, "checkout", "feat-switched")
	preview = deleteWorktreeAs(app, path, "")
	if deleted := deleteWorktreeAs(app, path, preview.Unsaved.Token); !deleted.Success {
		t.Fatalf("saving and deleting it failed: %s", protocol.Deref(deleted.Error))
	}
	if saved := savedAt(listWorktrees(app, repo), path); saved == nil || saved.Branch != "feat-switched" {
		t.Fatalf("the saved worktree = %+v; want it on feat-switched", saved)
	}
	if restored := restoreWorktree(app, path); !restored.Success {
		t.Fatalf("restoring it failed: %s", protocol.Deref(restored.Error))
	}
	if body, err := os.ReadFile(filepath.Join(path, "unfinished.txt")); err != nil || string(body) != "unfinished\n" {
		t.Errorf("the unfinished file came back as %q, %v", body, err)
	}

	runGit(t, path, "checkout", "--detach")
	if refused := deleteWorktreeAs(app, path, ""); refused.Success || refused.ReasonKind != "kept" {
		t.Errorf("deleting it detached = %+v; want it kept, with no changes offered for saving", refused)
	}
}

func TestASecondDeleteWaitsForTheSaveUnderWayInTheSameWorktree(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-twice")
	writeFile(t, filepath.Join(path, "unfinished.txt"), "unfinished\n")
	preview := deleteWorktreeAs(app, path, "")
	if preview.Unsaved == nil {
		t.Fatalf("deleting the dirty worktree = %+v; want a preview", preview)
	}

	begun := w.PauseAt(pausepoint.SavedCheckoutBegun)
	waiting := w.PauseAt(pausepoint.WorktreeClaimAwaited)
	id := uuid.NewString()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, SaveChanges: protocol.Ptr(preview.Unsaved.Token), RequestID: protocol.Ptr(id)})
	begun.Await()
	answered := make(chan struct{})
	var second error
	go func() {
		defer close(answered)
		second = cli.DeleteWorktree(path)
	}()
	if !waiting.AwaitBefore(answered) {
		t.Fatalf("the second delete answered %v while the first was still saving; want it to wait", second)
	}
	waiting.Release()
	begun.Release()

	first := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == id })
	<-answered
	if !first.Success || second != nil {
		t.Fatalf("the saving delete = %+v and the one that waited = %v; want both to find it deleted", first, second)
	}
	if restored := restoreWorktree(app, path); !restored.Success {
		t.Fatalf("restoring the saved changes failed: %s", protocol.Deref(restored.Error))
	}
	if body, err := os.ReadFile(filepath.Join(path, "unfinished.txt")); err != nil || string(body) != "unfinished\n" {
		t.Errorf("the unfinished file came back as %q, %v", body, err)
	}
}

func TestSavedWorktreeRecoveryAndProfileIsolationWorkThroughSymlinkedPaths(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))

	base, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	realDir := filepath.Join(base, "real")
	linkDir := filepath.Join(base, "link")
	realRepo := filepath.Join(realDir, "shop")
	if err := os.MkdirAll(realRepo, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(realDir, linkDir); err != nil {
		t.Fatal(err)
	}
	runGit(t, realRepo, "init", "-q", "-b", "main")
	commitFile(t, realRepo, "README.md", "shop\n")

	realPath := createWorktree(t, app, realRepo, "feat-symlink")
	symlinkedPath := filepath.Join(linkDir, filepath.Base(realPath))
	w.Launched(w.Spawn(app, fakeagent.Codex, symlinkedPath))

	if deleted := deleteWorktreeAs(app, symlinkedPath, ""); !deleted.Success {
		t.Fatalf("deleting through symlinked path failed: %s", protocol.Deref(deleted.Error))
	}
	if _, err := os.Lstat(realPath); !os.IsNotExist(err) {
		t.Fatalf("worktree still exists at %s: %v", realPath, err)
	}

	if mine := savedAt(listWorktrees(app, realRepo), realPath); mine == nil || mine.Recovery == nil {
		t.Fatalf("owner profile list = %+v; want recovery for %s", mine, realPath)
	}
	if theirs := savedAt(listWorktrees(side, realRepo), realPath); theirs != nil {
		t.Fatalf("other profile list = %+v; want saved worktree hidden for %s", theirs, realPath)
	}
	if refused := restoreWorktree(side, symlinkedPath); refused.Success || refused.ReasonKind != "unauthorized" {
		t.Fatalf("other profile restoring missing symlinked path = %+v; want unauthorized", refused)
	}
	if refused := discardWorktree(side, symlinkedPath, ""); refused.Success || refused.ReasonKind != "unauthorized" || refused.Loss != nil {
		t.Fatalf("other profile discarding missing symlinked path = %+v; want unauthorized without loss", refused)
	}

	puttingBack := w.PauseAt(pausepoint.SavedCheckoutPuttingBack)
	claimWaited := w.PauseAt(pausepoint.WorktreeClaimAwaited)
	restoreID := uuid.NewString()
	app.Send(protocol.WorktreeRestoreMessage{Cmd: protocol.CmdWorktreeRestore, Path: symlinkedPath, RequestID: protocol.Ptr(restoreID)})
	puttingBack.Await()

	deleteDone := make(chan struct{})
	var deleteErr error
	go func() {
		defer close(deleteDone)
		deleteErr = w.Client().DeleteWorktree(realPath)
	}()
	waited := claimWaited.AwaitBefore(deleteDone)
	if waited {
		claimWaited.Release()
	}
	puttingBack.Release()

	restored := testworld.Await(app, protocol.EventWorktreeRestoreResult, func(e protocol.WorktreeRestoreResultEvent) bool {
		return protocol.Deref(e.RequestID) == restoreID
	}).WorktreeRestoreResult
	<-deleteDone
	if !waited {
		t.Fatalf("delete on canonical path did not wait for restore on symlinked path")
	}
	if !restored.Success {
		t.Fatalf("restoring missing symlinked path failed: %s", protocol.Deref(restored.Error))
	}
	if deleteErr != nil {
		t.Fatalf("delete after restore failed: %v", deleteErr)
	}

	if restoredAgain := restoreWorktree(app, symlinkedPath); !restoredAgain.Success {
		t.Fatalf("restoring again via symlinked path failed: %s", protocol.Deref(restoredAgain.Error))
	}
	if _, err := os.Stat(filepath.Join(realPath, "README.md")); err != nil {
		t.Errorf("restored worktree lacks README.md: %v", err)
	}
}

func TestASavedWorktreeNoSessionWorkedInStaysOpenWhenNoProfileRemovedIt(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	repo := newRepo(t, "shop")

	swept := createWorktree(t, app, repo, "feat-swept")
	setSetting(t, app, "worktree_sweep_enabled", "true")
	refreshWorktrees(t, cli)
	sweepAwaitSwept(app, swept)
	w.awaitJobsSettled()
	setSetting(t, app, "worktree_sweep_enabled", "false")

	unnamed := createWorktree(t, app, repo, "feat-unnamed")
	if err := cli.DeleteWorktree(unnamed); err != nil {
		t.Fatalf("deleting %s from a shell that names no profile: %v", unnamed, err)
	}

	for _, path := range []string{swept, unnamed} {
		for _, peer := range []*testworld.Peer{app, side} {
			saved := savedAt(listWorktrees(peer, repo), path)
			if saved == nil || saved.Recovery == nil {
				t.Errorf("a profile lists %+v for %s; want its recovery, since no profile owns it", saved, path)
			}
		}
	}
	if restored := restoreWorktree(app, swept); !restored.Success {
		t.Errorf("restoring the swept %s: %s", swept, protocol.Deref(restored.Error))
	}
	if refused := discardWorktree(side, unnamed, ""); refused.ReasonKind != "needs_consent" {
		t.Errorf("discarding %s = %+v; want the loss to approve", unnamed, refused)
	}
	if restored := restoreWorktree(side, unnamed); !restored.Success {
		t.Errorf("restoring %s: %s", unnamed, protocol.Deref(restored.Error))
	}
}

func TestASavedWorktreeTwoProfilesWorkedInStaysWithBothWhenAThirdDeletesIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	third := w.AppOn(string(createProfile(app, "Third").ID))
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-shared")
	for _, peer := range []*testworld.Peer{app, side} {
		session := w.Spawn(peer, fakeagent.Codex, path)
		w.Launched(session)
		closeSessions(t, peer, session)
	}
	if refusedDelete := deleteWorktreeAs(third, path, ""); refusedDelete.Success || refusedDelete.ReasonKind != "kept" {
		t.Fatalf("a profile that never worked there deleting %s = %+v; want kept", path, refusedDelete)
	}
	if err := w.Client().DeleteWorktree(path); err != nil {
		t.Fatalf("deleting %s from an unscoped shell: %v", path, err)
	}

	if saved := savedAt(listWorktrees(third, repo), path); saved != nil {
		t.Errorf("a profile that never worked there lists %+v; want it hidden", saved)
	}
	if refused := restoreWorktree(third, path); refused.Success || refused.ReasonKind != "unauthorized" {
		t.Errorf("a profile that never worked there restoring = %+v; want unauthorized", refused)
	}
	for _, peer := range []*testworld.Peer{app, side} {
		if saved := savedAt(listWorktrees(peer, repo), path); saved == nil || saved.Recovery == nil {
			t.Errorf("a profile that worked there lists %+v; want its recovery", saved)
		}
	}
	if restored := restoreWorktree(side, path); !restored.Success {
		t.Errorf("restoring %s: %s", path, protocol.Deref(restored.Error))
	}
}

func TestASavedWorktreeKeepsItsOwnerAndADeleteIsKeptWhileProfileHistoryCannotBeRead(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	repo := newRepo(t, "shop")

	path1 := createWorktree(t, app, repo, "feat-fail-closed-1")
	w.Launched(w.Spawn(app, fakeagent.Codex, path1))
	if deleted := deleteWorktreeAs(app, path1, ""); !deleted.Success {
		t.Fatalf("deleting %s: %s", path1, protocol.Deref(deleted.Error))
	}
	path2 := createWorktree(t, app, repo, "feat-fail-closed-2")
	w.Launched(w.Spawn(app, fakeagent.Codex, path2))

	restoreReads := w.RefuseSessionDirectoryReads()
	if saved := savedAt(listWorktrees(side, repo), path1); saved != nil {
		t.Errorf("another profile lists %+v with unreadable session history; want it hidden", saved)
	}
	if saved := savedAt(listWorktrees(app, repo), path1); saved == nil || saved.Recovery == nil {
		t.Errorf("the owner lists %+v with unreadable session history; want its recovery, recorded when it was saved", saved)
	}
	if kept := deleteWorktreeAs(app, path2, ""); kept.Success {
		t.Errorf("deleting %s with unreadable session history succeeded; want it kept, since its owner cannot be known", path2)
	}
	if _, err := os.Stat(path2); err != nil {
		t.Errorf("the kept %s is gone: %v", path2, err)
	}
	if refused := restoreWorktree(side, path1); refused.Success || refused.ReasonKind != "unauthorized" {
		t.Errorf("other profile restore during DB read failure = %+v; want unauthorized", refused)
	}
	if refused := discardWorktree(side, path1, ""); refused.Success || refused.ReasonKind != "unauthorized" || refused.Loss != nil {
		t.Errorf("other profile discard during DB read failure = %+v; want unauthorized without loss", refused)
	}

	restoreReads()
	if refused := restoreWorktree(side, path1); refused.Success || refused.ReasonKind != "unauthorized" {
		t.Errorf("other profile restore after DB recovers = %+v; want unauthorized", refused)
	}
	if restored := restoreWorktree(app, path1); !restored.Success {
		t.Fatalf("owner profile restore after DB recovers failed: %s", protocol.Deref(restored.Error))
	}
}

func TestPrunableWorktreeCanBeDeletedAndOrphanedSavedWorktreeCanBeDiscarded(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()

	repo := newRepo(t, "shop")
	prunable := createWorktree(t, app, repo, "feat-prunable")
	if err := os.RemoveAll(prunable); err != nil {
		t.Fatal(err)
	}
	refreshWorktrees(t, cli)
	sweepAwaitState(app, prunable, func(wt protocol.Worktree) bool {
		return protocol.Deref(wt.SweepStatus) == "kept_stale"
	})

	if deleted := deleteWorktreeAs(app, prunable, ""); !deleted.Success {
		t.Fatalf("deleting prunable worktree failed: %s", protocol.Deref(deleted.Error))
	}
	if listed, err := cli.WorktreeList(repo, 0); err != nil || slices.Contains(worktreeCreatePaths(listed.Worktrees), prunable) {
		t.Errorf("prunable worktree still listed after delete: %+v, %v", listed, err)
	}
	if porcelain := runGit(t, repo, "worktree", "list", "--porcelain"); strings.Contains(porcelain, prunable) {
		t.Errorf("git still registers prunable worktree after delete:\n%s", porcelain)
	}

	goneRepo := newRepo(t, "gone")
	orphan := createWorktree(t, app, goneRepo, "feat-orphan")
	w.Launched(w.Spawn(app, fakeagent.Codex, orphan))
	if deleted := deleteWorktreeAs(app, orphan, ""); !deleted.Success {
		t.Fatalf("deleting %s before removing main repo: %s", orphan, protocol.Deref(deleted.Error))
	}
	if err := os.RemoveAll(goneRepo); err != nil {
		t.Fatal(err)
	}

	asked := discardWorktree(app, orphan, "")
	if asked.Success || asked.ReasonKind != "needs_consent" || asked.Loss == nil || asked.Loss.Token == "" || len(asked.Loss.Commits) != 0 || len(asked.Loss.Files) != 0 {
		t.Fatalf("discarding orphaned saved worktree without consent = %+v; want needs_consent with empty loss and token", asked)
	}
	if done := discardWorktree(app, orphan, asked.Loss.Token); !done.Success {
		t.Fatalf("discarding orphaned saved worktree with consent failed: %s", protocol.Deref(done.Error))
	}
	if saved := savedAt(listWorktrees(app, ""), orphan); saved != nil {
		t.Errorf("orphaned saved worktree still listed after discard: %+v", saved)
	}
}

func TestDeletingAWorktreeRefusesChangesWrittenAfterUnsavedCheckAndKeepsLiveSessions(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-toctou")
	session := w.Spawn(app, fakeagent.Codex, path)
	w.Launched(session)

	assertSessionAlive := func(when string) {
		t.Helper()
		sessions, err := cli.Query("")
		if err != nil || len(sessions) != 1 || string(sessions[0].ID) != session {
			t.Errorf("%s: sessions = %+v, %v; want %s still running", when, sessions, err, session)
		}
	}

	begun := w.PauseEvery(pausepoint.SavedCheckoutBegun)
	id1 := uuid.NewString()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, RequestID: protocol.Ptr(id1), CloseSessions: protocol.Ptr(true)})
	begun.Await()
	writeFile(t, filepath.Join(path, "late.txt"), "written after UnsavedFiles\n")
	begun.Release()

	first := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool {
		return protocol.Deref(r.RequestID) == id1
	})
	if first.Success || first.ReasonKind != "dirty_worktree" || first.Unsaved == nil || len(first.Unsaved.Files) == 0 {
		t.Fatalf("clean delete after late write = %+v; want dirty_worktree refusal with preview", first)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("clean delete TOCTOU refusal left saved refs: %v", refs)
	}
	if saved := savedAt(listWorktrees(app, repo), path); saved != nil {
		t.Errorf("clean delete TOCTOU refusal left saved row: %+v", saved)
	}
	if body, err := os.ReadFile(filepath.Join(path, "late.txt")); err != nil || string(body) != "written after UnsavedFiles\n" {
		t.Errorf("late.txt after clean delete refusal = %q, %v", body, err)
	}
	assertSessionAlive("after clean delete TOCTOU refusal")

	id2 := uuid.NewString()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, SaveChanges: protocol.Ptr(first.Unsaved.Token), RequestID: protocol.Ptr(id2), CloseSessions: protocol.Ptr(true)})
	begun.Await()
	writeFile(t, filepath.Join(path, "late.txt"), "edited after approval\n")
	begun.Release()

	second := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool {
		return protocol.Deref(r.RequestID) == id2
	})
	if second.Success || second.ReasonKind != "dirty_worktree" || second.Unsaved == nil || second.Unsaved.Token == first.Unsaved.Token {
		t.Fatalf("approved dirty delete after late edit = %+v; want dirty_worktree refusal with fresh preview", second)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("approved delete TOCTOU refusal left saved refs: %v", refs)
	}
	if saved := savedAt(listWorktrees(app, repo), path); saved != nil {
		t.Errorf("approved delete TOCTOU refusal left saved row: %+v", saved)
	}
	assertSessionAlive("after approved delete TOCTOU refusal")

	recorded := w.PauseAt(pausepoint.SavedCheckoutRecorded)
	id3 := uuid.NewString()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, SaveChanges: protocol.Ptr(second.Unsaved.Token), RequestID: protocol.Ptr(id3), CloseSessions: protocol.Ptr(true)})
	begun.Await()
	begun.Release()
	recorded.Await()
	writeFile(t, filepath.Join(path, "during-remove.txt"), "written before RemoveSavedCheckout\n")
	recorded.Release()

	third := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool {
		return protocol.Deref(r.RequestID) == id3
	})
	if third.Success || third.ReasonKind != "kept" {
		t.Fatalf("delete when RemoveSavedCheckout refuses = %+v; want kept", third)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("refused RemoveSavedCheckout left saved refs: %v", refs)
	}
	if body, err := os.ReadFile(filepath.Join(path, "during-remove.txt")); err != nil || string(body) != "written before RemoveSavedCheckout\n" {
		t.Errorf("during-remove.txt after refused RemoveSavedCheckout = %q, %v", body, err)
	}
	assertSessionAlive("after refused RemoveSavedCheckout")
}

func TestCleanWorktreeWithCRLFLineEndingsCanBeDeletedAndRestored(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	repo := newRepo(t, "shop-crlf")

	writeFile(t, filepath.Join(repo, ".gitattributes"), "*.txt text eol=crlf\n")
	writeFile(t, filepath.Join(repo, "notes.txt"), "one\ntwo\n")
	runGit(t, repo, "add", ".gitattributes", "notes.txt")
	runGit(t, repo, "commit", "-m", "add crlf attributes")

	path := createWorktree(t, app, repo, "feat-crlf")
	w.Launched(w.Spawn(app, fakeagent.Codex, path))
	if body, err := os.ReadFile(filepath.Join(path, "notes.txt")); err != nil || string(body) != "one\r\ntwo\r\n" {
		t.Fatalf("notes.txt in CRLF worktree = %q, %v; want CRLF content", body, err)
	}
	if status := strings.TrimSpace(runGit(t, path, "status", "--porcelain")); status != "" {
		t.Fatalf("CRLF worktree git status = %q; want clean", status)
	}

	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("deleting clean CRLF worktree failed: %+v", deleted)
	}
	if restored := restoreWorktree(app, path); !restored.Success {
		t.Fatalf("restoring CRLF worktree failed: %+v", restored)
	}
	if body, err := os.ReadFile(filepath.Join(path, "notes.txt")); err != nil || string(body) != "one\r\ntwo\r\n" {
		t.Fatalf("restored notes.txt = %q, %v; want CRLF content preserved", body, err)
	}
}

func TestClientDisconnectDuringRestoreDoesNotStrandCheckout(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	repo := newRepo(t, "shop-disconnect")
	path := createWorktree(t, app, repo, "feat-disconnect")
	session := w.Spawn(app, fakeagent.Codex, path)
	takeTurn(app, w.Launched(session), session)
	writeFile(t, filepath.Join(path, "kept.txt"), "still here\n")
	closeSession(t, w.Client(), session, "done")
	awaitClosed(app, session)

	refused := deleteWorktreeAs(app, path, "")
	if refused.Success || refused.Unsaved == nil {
		t.Fatalf("dirty delete = %+v; want unsaved token", refused)
	}
	if deleted := deleteWorktreeAs(app, path, refused.Unsaved.Token); !deleted.Success {
		t.Fatalf("delete with consent = %+v", deleted)
	}

	puttingBack := w.PauseAt(pausepoint.SavedCheckoutPuttingBack)
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatalf("dial daemon socket: %v", err)
	}
	if err := json.NewEncoder(conn).Encode(protocol.WorktreeRestoreMessage{
		Cmd:  protocol.CmdWorktreeRestore,
		Path: path,
	}); err != nil {
		_ = conn.Close()
		t.Fatalf("send restore over socket: %v", err)
	}
	puttingBack.Await()
	_ = conn.Close()
	puttingBack.Release()

	if _, err := w.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}); err != nil {
		t.Fatalf("reopening session after client disconnect during restore failed: %v", err)
	}
	w.Launched(session)
	if body, err := os.ReadFile(filepath.Join(path, "kept.txt")); err != nil || string(body) != "still here\n" {
		t.Fatalf("kept.txt after restore = %q, %v; want saved content", body, err)
	}
	if row := savedAt(listWorktrees(app, repo), path); row != nil {
		t.Fatalf("saved row after disconnect-during-restore = %+v; want forgotten", row)
	}
}

func TestCreatingAWorktreeForTheSameBranchAtAnotherPathWaitsForAnInFlightOperation(t *testing.T) {
	w := newWorld(t)
	app, creator := w.App(), w.App()
	repo := newRepo(t, "shop-branch-lock")
	pathA := createWorktree(t, app, repo, "feat-branch-lock")
	pathB := pathA + "-other"
	if deleted := deleteWorktreeAs(app, pathA, ""); !deleted.Success {
		t.Fatalf("deleting %s: %s", pathA, protocol.Deref(deleted.Error))
	}

	puttingBack := w.PauseAt(pausepoint.SavedCheckoutPuttingBack)
	claimWaited := w.PauseEvery(pausepoint.WorktreeClaimAwaited)
	restoreID := uuid.NewString()
	app.Send(protocol.WorktreeRestoreMessage{Cmd: protocol.CmdWorktreeRestore, Path: pathA, RequestID: protocol.Ptr(restoreID)})
	puttingBack.Await()

	var created protocol.CreateWorktreeResultMessage
	createClosed := make(chan struct{})
	go func() {
		defer close(createClosed)
		created = testworld.Request(creator, protocol.CreateWorktreeFromBranchMessage{
			Cmd:      protocol.CmdCreateWorktreeFromBranch,
			MainRepo: repo,
			Branch:   "feat-branch-lock",
			Path:     protocol.Ptr(pathB),
		}, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	}()
	waited := claimWaited.AwaitBefore(createClosed)
	if waited {
		claimWaited.Release()
	}
	puttingBack.Release()

	restored := testworld.Await(app, protocol.EventWorktreeRestoreResult, func(e protocol.WorktreeRestoreResultEvent) bool {
		return protocol.Deref(e.RequestID) == restoreID
	}).WorktreeRestoreResult
	<-createClosed
	if !waited {
		t.Fatalf("creating %s for feat-branch-lock did not wait for restore at %s", pathB, pathA)
	}
	if !restored.Success {
		t.Fatalf("restoring %s failed: %s", pathA, protocol.Deref(restored.Error))
	}
	if created.Success {
		t.Fatalf("creating %s succeeded while feat-branch-lock was restored at %s", pathB, pathA)
	}
	if _, err := os.Stat(pathB); !os.IsNotExist(err) {
		t.Errorf("conflicting create left %s on disk: %v", pathB, err)
	}

	begun := w.PauseAt(pausepoint.SavedCheckoutBegun)
	deleteID := uuid.NewString()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: pathA, RequestID: protocol.Ptr(deleteID)})
	begun.Await()

	var created2 protocol.CreateWorktreeResultMessage
	createClosed2 := make(chan struct{})
	go func() {
		defer close(createClosed2)
		created2 = testworld.Request(creator, protocol.CreateWorktreeFromBranchMessage{
			Cmd:      protocol.CmdCreateWorktreeFromBranch,
			MainRepo: repo,
			Branch:   "feat-branch-lock",
			Path:     protocol.Ptr(pathB),
		}, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	}()
	waited2 := claimWaited.AwaitBefore(createClosed2)
	if waited2 {
		claimWaited.Release()
	}
	begun.Release()

	deleted := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool {
		return protocol.Deref(r.RequestID) == deleteID
	})
	<-createClosed2
	if !waited2 {
		t.Fatalf("creating %s for feat-branch-lock did not wait for delete at %s", pathB, pathA)
	}
	if !deleted.Success {
		t.Fatalf("deleting %s failed: %s", pathA, protocol.Deref(deleted.Error))
	}
	if created2.Success || !strings.Contains(protocol.Deref(created2.Error), "saved work") {
		t.Fatalf("creating %s after delete saved %s = %+v (%s); want refusal naming saved work", pathB, pathA, created2, protocol.Deref(created2.Error))
	}
	if _, err := os.Stat(pathB); !os.IsNotExist(err) {
		t.Errorf("refused create left %s on disk: %v", pathB, err)
	}
}
