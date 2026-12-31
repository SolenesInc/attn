package daemon_test

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAFailedDeleteDoesNotRegisterAnUnknownWorktree(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "external")
	runGit(t, repo, "worktree", "add", "-b", "external", path)
	sweepDirty(t, path)
	refused := testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path},
		protocol.EventDeleteWorktreeResult, func(protocol.DeleteWorktreeResultMessage) bool { return true })
	if refused.Success || refused.ReasonKind != "dirty_worktree" {
		t.Fatalf("deleting an unknown dirty checkout = %+v, want a dirty refusal", refused)
	}
	if listed, err := cli.WorktreeList(repo, 0); err != nil || len(listed.Worktrees) != 0 {
		t.Errorf("failed deletion registered the unknown checkout: %+v, %v", listed, err)
	}
}

func TestADeleteKeepsAWorktreeSessionsWorkInUntilAskedToCloseThemAndKeepsADirtyOneEither(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-dirty")
	session := w.Spawn(app, fakeagent.Codex, path)
	w.Launched(session)
	if err := os.WriteFile(filepath.Join(path, "local.txt"), []byte("local change\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	deleteWorktree := func(closeSessions bool) protocol.DeleteWorktreeResultMessage {
		return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, CloseSessions: protocol.Ptr(closeSessions)},
			protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	}

	if refused := deleteWorktree(false); refused.Success || refused.ReasonKind != "in_use" || !strings.Contains(protocol.Deref(refused.Error), "shop--feat-dirty") {
		t.Errorf("deleting the worktree a session works in = %+v; want a refusal as in use naming the session", refused)
	}
	olderClient := testworld.Request(app, map[string]any{"cmd": protocol.CmdDeleteWorktree, "path": path, "force": true},
		protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	if olderClient.Success || olderClient.ReasonKind != "in_use" {
		t.Errorf("an older client's forced delete = %+v; want the same refusal as in use", olderClient)
	}
	if refused := deleteWorktree(true); refused.Success || refused.ReasonKind != "dirty_worktree" {
		t.Errorf("deleting the dirty worktree with its sessions closed = %+v; want a refusal as dirty", refused)
	}
	if _, err := os.Stat(filepath.Join(path, "local.txt")); err != nil {
		t.Errorf("the refused delete lost the local change: %v", err)
	}
	if surface, err := cli.WorktreeList(repo, 0); err != nil || !slices.Equal(worktreeCreatePaths(surface.Worktrees), []string{path}) {
		t.Errorf("the worktree surface after the refused delete = %+v, %v; want %s still listed", surface, err, path)
	}
	if sessions, err := cli.Query(""); err != nil || len(sessions) != 1 || string(sessions[0].ID) != session {
		t.Errorf("sessions after the refused delete = %+v, %v; want %s still there", sessions, err, session)
	}

	commitFile(t, path, "local.txt", "local change\n")
	if deleted := deleteWorktree(true); !deleted.Success {
		t.Fatalf("deleting the committed worktree failed: %s", protocol.Deref(deleted.Error))
	}
	for _, want := range []protocol.GitOperationStatus{protocol.GitOperationStatusFailed, protocol.GitOperationStatusSucceeded} {
		started := testworld.Await(app, protocol.EventGitOperationStarted, func(e protocol.GitOperationStartedMessage) bool {
			return e.Operation.Kind == protocol.GitOperationKindDeleteWorktree
		}).Operation
		finished := testworld.Await(app, protocol.EventGitOperationFinished, func(e protocol.GitOperationFinishedMessage) bool {
			return e.Operation.ID == started.ID
		}).Operation
		if started.ID == "" || started.Status != protocol.GitOperationStatusRunning || protocol.Deref(started.Path) != path {
			t.Errorf("the delete reported starting as %+v; want a running delete of %s", started, path)
		}
		if finished.Status != want || finished.FinishedAt == nil || finished.DurationMs == nil {
			t.Errorf("the delete reported finishing as %+v; want %s with its finish time and duration", finished, want)
		}
	}
	if surface, err := cli.WorktreeList(repo, 0); err != nil || len(surface.Worktrees) != 0 {
		t.Errorf("the registry after the delete = %+v, %v; want it empty", surface, err)
	}
	testworld.Await(app, protocol.EventSessionUnregistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && string(e.Session.ID) == session
	})
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Errorf("the delete left the directory: %v", err)
	}
	if !worktreeDeleteBranchExists(repo, "feat-dirty") {
		t.Error("the delete removed the branch; it must stay so the worktree can come back")
	}
	if sessions, err := cli.Query(""); err != nil || len(sessions) != 0 {
		t.Errorf("sessions after the delete = %+v, %v; want none", sessions, err)
	}
}

func TestADeleteKeepsAWorktreeAProgramWorksInUntilItStops(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-served")
	worker := exec.Command("sleep", "600")
	worker.Dir = path
	if err := worker.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = worker.Process.Kill(); _ = worker.Wait() })
	deleteWorktree := func() protocol.DeleteWorktreeResultMessage {
		return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path},
			protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	}

	want := fmt.Sprintf("sleep (pid %d) works inside it", worker.Process.Pid)
	if kept := deleteWorktree(); kept.Success || !strings.Contains(protocol.Deref(kept.Error), want) {
		t.Fatalf("deleting a worktree a program works in = %+v (%s); want it kept, naming %q", kept, protocol.Deref(kept.Error), want)
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("the kept worktree is gone: %v", err)
	}
	_ = worker.Process.Kill()
	_ = worker.Wait()
	if deleted := deleteWorktree(); !deleted.Success {
		t.Fatalf("deleting the worktree once its program stopped failed: %s", protocol.Deref(deleted.Error))
	}
}

func TestADeleteNeverNamesOrClosesAnotherProfilesSessions(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-both")
	spawn := func(peer *testworld.Peer, label string) string {
		session := w.Spawn(peer, fakeagent.Codex, path, func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr(label) })
		w.Launched(session)
		return session
	}
	theirs := spawn(side, "side-errand")
	deleteWorktree := func(closeSessions bool) protocol.DeleteWorktreeResultMessage {
		return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, CloseSessions: protocol.Ptr(closeSessions)},
			protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	}
	assertKept := func(when string, refused protocol.DeleteWorktreeResultMessage, named string) {
		t.Helper()
		why := protocol.Deref(refused.Error)
		if refused.Success || refused.ReasonKind != "kept" || !strings.Contains(why, "another profile") || strings.Contains(why, "side-errand") || !strings.Contains(why, named) {
			t.Errorf("%s = %+v (%s); want it kept for another profile's session without naming it, naming %q", when, refused, why, named)
		}
	}

	assertKept("deleting a worktree another profile works in", deleteWorktree(false), "")
	assertKept("deleting it with sessions closed", deleteWorktree(true), "")
	mine := spawn(app, "my-errand")
	assertKept("deleting it while both profiles work in it", deleteWorktree(true), "my-errand")
	if err := cli.DeleteWorktree(path); err == nil || strings.Contains(err.Error(), "errand") || !strings.Contains(err.Error(), "--profile") {
		t.Errorf("deleting from a shell that names no profile = %v; want it kept, asking for --profile and naming no session", err)
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("the kept worktree is gone: %v", err)
	}
	if !slices.ContainsFunc(w.App().Initial.Sessions, func(s protocol.Session) bool { return string(s.ID) == mine }) {
		t.Errorf("a refused delete closed session %s", mine)
	}
	if !slices.ContainsFunc(w.AppOn(side.SelectedProfile()).Initial.Sessions, func(s protocol.Session) bool { return string(s.ID) == theirs }) {
		t.Errorf("a refused delete closed session %s", theirs)
	}

	closeSessions(t, side, theirs)
	if deleted := deleteWorktree(true); !deleted.Success {
		t.Fatalf("deleting it once only this profile works in it: %s", protocol.Deref(deleted.Error))
	}
}

func worktreeDeleteBranchExists(repo, branch string) bool {
	cmd := exec.Command("git", "rev-parse", "--verify", "--quiet", "refs/heads/"+branch)
	cmd.Dir = repo
	return cmd.Run() == nil
}

func TestWithRerereOnADeleteRemovesAWorktreeAfterItsMergeButKeepsOneStillMerging(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	runGit(t, repo, "config", "rerere.enabled", "true")
	merged := createWorktree(t, app, repo, "feat-merged")
	merging := createWorktree(t, app, repo, "feat-merging")
	commitFile(t, repo, "README.md", "main's line\n")
	resolve := func(path, content string) {
		t.Helper()
		commitFile(t, path, "README.md", "the branch's line\n")
		cmd := exec.Command("git", "-c", "user.name=attn", "-c", "user.email=attn@example.test", "merge", "main")
		cmd.Dir = path
		if out, err := cmd.CombinedOutput(); err == nil {
			t.Fatalf("merge in %s met no conflict:\n%s", path, out)
		}
		if err := os.WriteFile(filepath.Join(path, "README.md"), []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
		runGit(t, path, "add", "README.md")
	}
	deleteWorktree := func(path string) protocol.DeleteWorktreeResultMessage {
		return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path},
			protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	}

	resolve(merged, "both lines\n")
	runGit(t, merged, "commit", "-q", "--no-edit")
	resolve(merging, "the branch's line\n")

	if kept := deleteWorktree(merging); kept.Success || !strings.Contains(protocol.Deref(kept.Error), "a Git operation is in progress (MERGE_HEAD)") {
		t.Errorf("deleting a worktree with a merge to commit = %+v (%s); want it kept for the merge", kept, protocol.Deref(kept.Error))
	}
	if deleted := deleteWorktree(merged); !deleted.Success {
		t.Errorf("deleting a worktree whose merge is finished failed: %s", protocol.Deref(deleted.Error))
	}
}

func TestDeletingAWorktreeDropsItsInstallButKeepsAPrivateIgnoredFile(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	path := createWorktree(t, app, repo, "feat-install")
	commitFile(t, path, ".gitignore", "node_modules/\n.env\n")
	commitFile(t, path, "package.json", "{}\n")
	for name, content := range map[string]string{"node_modules/.modules.yaml": "x", "node_modules/left-pad/index.js": "x", ".env": "TOKEN=only-copy\n"} {
		full := filepath.Join(path, name)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	deleteWorktree := func() protocol.DeleteWorktreeResultMessage {
		return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path},
			protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	}

	if kept := deleteWorktree(); kept.Success || kept.ReasonKind != "kept" || !strings.Contains(protocol.Deref(kept.Error), ".env") {
		t.Fatalf("deleting a worktree holding a private .env = %+v; want it kept, naming .env", kept)
	}
	if content, err := os.ReadFile(filepath.Join(path, ".env")); err != nil || string(content) != "TOKEN=only-copy\n" {
		t.Fatalf("the kept worktree's .env = %q, %v", content, err)
	}

	if err := os.Remove(filepath.Join(path, ".env")); err != nil {
		t.Fatal(err)
	}
	if deleted := deleteWorktree(); !deleted.Success {
		t.Fatalf("deleting the worktree whose only ignored entry is its install failed: %s", protocol.Deref(deleted.Error))
	}
	if _, err := os.Lstat(path); !os.IsNotExist(err) {
		t.Errorf("the delete left the directory: %v", err)
	}
	if !worktreeDeleteBranchExists(repo, "feat-install") {
		t.Error("the delete removed the branch")
	}
}
