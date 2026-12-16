package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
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
	msg := protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, RequestID: protocol.Ptr(id)}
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
	side := w.AppOn(createProfile(app, "Side").ID)
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-saved")
	w.Launched(w.Spawn(app, fakeagent.Codex, path))
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("deleting the clean worktree failed: %s", protocol.Deref(deleted.Error))
	}

	mine := savedAt(listWorktrees(app, repo), path)
	if mine == nil || mine.Phase != protocol.SavedWorktreePhaseSaved || mine.Branch != "feat-saved" || mine.Recovery == nil ||
		!slices.Equal(mine.Recovery.Actions, []protocol.WorktreeRecoveryAction{protocol.WorktreeRecoveryActionRestore}) {
		t.Fatalf("the saved worktree as the profile that worked there lists it = %+v; want saved on feat-saved with Restore", mine)
	}
	theirs := savedAt(listWorktrees(side, repo), path)
	if theirs == nil || theirs.Phase != protocol.SavedWorktreePhaseSaved || theirs.Recovery != nil {
		t.Fatalf("the saved worktree as another profile lists it = %+v; want it listed as saved without its recovery", theirs)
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
	side := w.AppOn(createProfile(app, "Side").ID)
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-dirty")
	w.Launched(w.Spawn(app, fakeagent.Codex, path))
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

	if hidden := deleteWorktreeAs(side, path, ""); hidden.Success || hidden.ReasonKind != "dirty_worktree" || hidden.Unsaved != nil {
		t.Errorf("another profile deleting it = %+v; want the dirty refusal without the preview", hidden)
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
