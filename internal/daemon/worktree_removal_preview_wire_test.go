package daemon_test

import (
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAPreviewOfWorktreeRemovalAppliesOneRuleToTrackedWorktreesAndChangesNothing(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	idle := createWorktree(t, app, repo, "feat-idle")
	previewWrite(t, idle, ".gitignore", "node_modules/\n.env\n")
	previewWrite(t, idle, "package.json", "{}\n")
	previewCommit(t, idle, 20*24*time.Hour)
	previewWrite(t, idle, "node_modules/.modules.yaml", "x")
	previewWrite(t, idle, "node_modules/left-pad/index.js", "module.exports = 1\n")
	busy := createWorktree(t, app, repo, "feat-busy")
	previewCommit(t, busy, 20*24*time.Hour)
	dirty := createWorktree(t, app, repo, "feat-dirty")
	previewCommit(t, dirty, 20*24*time.Hour)
	private := createWorktree(t, app, repo, "feat-private")
	previewWrite(t, private, ".gitignore", ".env\n")
	previewCommit(t, private, 20*24*time.Hour)
	previewWrite(t, private, ".env", "TOKEN=only-copy\n")
	discovered := filepath.Join(filepath.Dir(repo), "shop--feat-discovered")
	runGit(t, repo, "worktree", "add", "-b", "feat-discovered", discovered)
	previewCommit(t, discovered, 20*24*time.Hour)
	switched := createWorktree(t, app, repo, "feat-switched")
	previewCommit(t, switched, 20*24*time.Hour)
	stale := createWorktree(t, app, repo, "feat-stale-lock")
	previewCommit(t, stale, 20*24*time.Hour)
	previewWrite(t, strings.TrimSpace(runGit(t, stale, "rev-parse", "--absolute-git-dir")), "index.lock", "")
	otherLock := createWorktree(t, app, repo, "feat-other-lock")
	previewCommit(t, otherLock, 20*24*time.Hour)
	previewWrite(t, strings.TrimSpace(runGit(t, otherLock, "rev-parse", "--absolute-git-dir")), "ORIG_HEAD.lock", "")
	reset := createWorktree(t, app, repo, "feat-reset")
	previewCommit(t, reset, 20*24*time.Hour)
	ownRef := createWorktree(t, app, repo, "feat-own-ref")
	previewCommit(t, ownRef, 20*24*time.Hour)
	onlyHere := strings.TrimSpace(runGit(t, ownRef, "commit-tree", "-m", "only here", "HEAD^{tree}"))
	runGit(t, ownRef, "update-ref", "refs/worktree/bench", onlyHere)
	landed := createWorktree(t, app, repo, "feat-landed")
	previewCommit(t, landed, 20*24*time.Hour)
	runGit(t, landed, "update-ref", "refs/worktree/land/main", "HEAD")
	manual := filepath.Join(filepath.Dir(repo), "shop--feat-manual")
	runGit(t, repo, "worktree", "add", "-b", "feat-manual", manual)
	previewCommit(t, manual, 20*24*time.Hour)
	refreshWorktrees(t, cli)
	for _, path := range []string{discovered, manual} {
		sweepAwaitState(app, path, func(protocol.Worktree) bool { return true })
	}
	session := w.Spawn(app, fakeagent.Codex, discovered)
	w.Launched(session)
	closeSession(t, cli, session, "done")
	awaitClosed(app, session)
	w.awaitJobsSettled()
	for _, path := range []string{idle, busy, dirty, private, discovered, switched, stale, otherLock, reset, ownRef, landed, manual} {
		previewAge(t, path, 20*24*time.Hour)
	}
	runGit(t, repo, "reflog", "expire", "--all")
	previewWrite(t, strings.TrimSpace(runGit(t, idle, "rev-parse", "--absolute-git-dir")), "REBASE_HEAD", runGit(t, idle, "rev-parse", "HEAD"))
	runGit(t, switched, "switch", "-q", "-c", "feat-switched-again")
	runGit(t, reset, "reset", "-q", "--soft", "HEAD")
	previewWrite(t, dirty, "draft.txt", "unfinished\n")
	previewAge(t, dirty, 20*24*time.Hour)
	if runtime.GOOS == "darwin" {
		runGit(t, idle, "fsmonitor--daemon", "start")
		t.Cleanup(func() { _ = exec.Command("git", "-C", idle, "fsmonitor--daemon", "stop").Run() })
	}
	worker := exec.Command("sleep", "600")
	worker.Dir = busy
	if err := worker.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = worker.Process.Kill(); _ = worker.Wait() })

	before := previewSnapshot(t, cli, filepath.Dir(repo), repo)
	preview, err := cli.WorktreeRemovalPreview()
	if err != nil {
		t.Fatal(err)
	}
	decided := previewByPath(preview)
	for _, want := range []struct {
		path   string
		action protocol.WorktreeRemovalAction
		reason string
	}{
		{idle, "idle", "past the 7 days idle window"},
		{busy, "keep", fmt.Sprintf("sleep (pid %d) works inside it", worker.Process.Pid)},
		{dirty, "keep", "1 unfinished change"},
		{private, "keep", "ignored .env may hold files"},
		{discovered, "keep", "used 0 days ago; the idle window is 7 days"},
		{switched, "keep", "used 0 days ago; the idle window is 7 days"},
		{stale, "keep", "a stale git lock, index.lock, left 20 days ago with no process inside"},
		{otherLock, "keep", "a stale git lock, ORIG_HEAD.lock, left 20 days ago"},
		{reset, "keep", "used 0 days ago; the idle window is 7 days"},
		{ownRef, "keep", "worktree-local refs/worktree/bench"},
		{landed, "idle", "past the 7 days idle window"},
		{manual, "keep", "no attn session or seed ever worked in it"},
	} {
		got := decided[want.path]
		if got.Action != want.action || !strings.Contains(strings.Join(got.Reasons, "; "), want.reason) {
			t.Errorf("%s = %s %q; want %s, saying %q", filepath.Base(want.path), got.Action, got.Reasons, want.action, want.reason)
		}
	}
	if reclaim := protocol.Deref(decided[idle].ReclaimableBytes); reclaim <= 0 {
		t.Errorf("the idle worktree frees %d bytes; want its measured size", reclaim)
	}
	if after := previewSnapshot(t, cli, filepath.Dir(repo), repo); after != before {
		t.Errorf("the preview changed something:\nbefore %s\nafter  %s", before, after)
	}
}

func TestThePreviewsIdleWindowFollowsTheIdleDaysSetting(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	idle := createWorktree(t, app, repo, "feat-idle")
	previewCommit(t, idle, 20*24*time.Hour)
	previewAge(t, idle, 20*24*time.Hour)
	runGit(t, repo, "reflog", "expire", "--all")
	for _, row := range []struct {
		days   string
		action protocol.WorktreeRemovalAction
	}{
		{"30", "keep"},
		{"14", "idle"},
	} {
		setSetting(t, app, "worktree_cleanup_idle_days", row.days)
		preview, err := cli.WorktreeRemovalPreview()
		if err != nil {
			t.Fatal(err)
		}
		if got := previewByPath(preview)[idle]; fmt.Sprint(preview.IdleDays) != row.days || got.Action != row.action {
			t.Errorf("with worktree_cleanup_idle_days=%s the preview's window is %d days and the 20-day-idle worktree reads %s %q; want %s", row.days, preview.IdleDays, got.Action, got.Reasons, row.action)
		}
	}
}

func TestWhenAVolumeRunsLowAPreviewRemovesTheLongestIdleUntilSpaceRecoversAndKeepsRecentWork(t *testing.T) {
	nearlyEnough, starved := previewVolume(t), previewVolume(t)
	vitals, err := json.Marshal(machinevitals.Vitals{Disks: []machinevitals.Disk{
		{Path: nearlyEnough, Free: 12_000_000_000 - 1},
		{Path: starved, Free: 5_000_000_000},
	}})
	if err != nil {
		t.Fatal(err)
	}
	w := &world{World: prepareWorld(t)}
	t.Setenv(machinevitals.EnvVitals, string(vitals))
	w.start()
	app, cli := w.App(), w.Client()
	agedWorktree := func(repo, branch string, age time.Duration) string {
		path := createWorktree(t, app, repo, branch)
		previewCommit(t, path, age)
		previewAge(t, path, age)
		return path
	}
	shop, deep, elsewhere := previewRepo(t, nearlyEnough, "shop"), previewRepo(t, starved, "deep"), newRepo(t, "elsewhere")
	shopSix := agedWorktree(shop, "feat-six", 6*24*time.Hour)
	shopFive := agedWorktree(shop, "feat-five", 5*24*time.Hour)
	deepSix := agedWorktree(deep, "feat-six", 6*24*time.Hour)
	deepFive := agedWorktree(deep, "feat-five", 5*24*time.Hour)
	deepOne := agedWorktree(deep, "feat-one", 24*time.Hour)
	unknown := agedWorktree(elsewhere, "feat-unknown", 6*24*time.Hour)

	preview, err := cli.WorktreeRemovalPreview()
	if err != nil {
		t.Fatal(err)
	}
	decided := previewByPath(preview)
	for _, want := range []struct {
		path   string
		action protocol.WorktreeRemovalAction
		reason string
	}{
		{shopSix, "low_space", "idle 6 days while its volume has 12.0 GB free, under 12.0 GB"},
		{shopFive, "keep", "used 5 days ago; the idle window is 7 days"},
		{deepSix, "low_space", "idle 6 days while its volume has 5.0 GB free"},
		{deepFive, "low_space", "idle 5 days while its volume has 5.0 GB free"},
		{deepOne, "keep", "used within 3 days, so it stays even while space is low"},
		{unknown, "keep", "free space on its volume is unknown, so only the idle window applies"},
	} {
		got := decided[want.path]
		if got.Action != want.action || !strings.Contains(strings.Join(got.Reasons, "; "), want.reason) {
			t.Errorf("%s = %s %q; want %s, saying %q", want.path, got.Action, got.Reasons, want.action, want.reason)
		}
		if got.Action == "low_space" && protocol.Deref(got.ReclaimableBytes) <= 0 {
			t.Errorf("%s goes early without a measured size: %+v", want.path, got)
		}
	}
}

func previewVolume(t *testing.T) string {
	t.Helper()
	dir, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	return dir
}

func previewRepo(t *testing.T, parent, name string) string {
	t.Helper()
	repo := filepath.Join(parent, name)
	if err := os.MkdirAll(repo, 0o755); err != nil {
		t.Fatal(err)
	}
	runGit(t, repo, "init", "-b", "main")
	commitFile(t, repo, "README.md", name+"\n")
	return repo
}

func previewByPath(preview *protocol.WorktreeRemovalPreview) map[string]protocol.WorktreeRemovalDecision {
	decided := map[string]protocol.WorktreeRemovalDecision{}
	for _, decision := range preview.Decisions {
		decided[decision.Path] = decision
	}
	return decided
}

func previewWrite(t *testing.T, root, name, body string) {
	t.Helper()
	full := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(full, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func previewCommit(t *testing.T, worktree string, age time.Duration) {
	t.Helper()
	previewWrite(t, worktree, filepath.Base(worktree)+".txt", "only here\n")
	runGit(t, worktree, "add", "-A")
	cmd := exec.Command("git", "-c", "user.name=attn", "-c", "user.email=attn@example.test", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "work")
	cmd.Dir = worktree
	stamp := time.Now().Add(-age).Format(time.RFC3339)
	cmd.Env = append(os.Environ(), "GIT_AUTHOR_DATE="+stamp, "GIT_COMMITTER_DATE="+stamp)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("commit in %s: %v\n%s", worktree, err, out)
	}
}

func previewAge(t *testing.T, worktree string, age time.Duration) {
	t.Helper()
	then := time.Now().Add(-age)
	gitDir := strings.TrimSpace(runGit(t, worktree, "rev-parse", "--absolute-git-dir"))
	for _, root := range []string{worktree, gitDir} {
		err := filepath.WalkDir(root, func(path string, _ fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			return os.Chtimes(path, then, then)
		})
		if err != nil {
			t.Fatal(err)
		}
	}
}

func previewSnapshot(t *testing.T, cli *client.Client, root, repo string) string {
	t.Helper()
	var files []string
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		files = append(files, fmt.Sprintf("%s %d %d", path, info.Size(), info.ModTime().UnixNano()))
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	listed, err := cli.WorktreeList(repo, 0)
	if err != nil {
		t.Fatal(err)
	}
	log, err := cli.WorktreeSweepLog(repo, 0)
	if err != nil {
		t.Fatal(err)
	}
	state, err := json.Marshal([]any{listed, log})
	if err != nil {
		t.Fatal(err)
	}
	return fmt.Sprintf("%d files %x; %s", len(files), sha256.Sum256([]byte(strings.Join(files, "\n"))), state)
}

func TestAWorktreeReachedThroughASymlinkStaysWhileProcessesUseIt(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	realRepo := newRepo(t, "shop")
	link := filepath.Join(t.TempDir(), "link")
	if err := os.Symlink(filepath.Dir(realRepo), link); err != nil {
		t.Fatal(err)
	}
	real := createWorktree(t, app, realRepo, "feat-linked")
	linked := filepath.Join(link, filepath.Base(real))

	inside := exec.Command("sleep", "600")
	inside.Dir = linked
	open, err := os.Create(filepath.Join(linked, "open.log"))
	if err != nil {
		t.Fatal(err)
	}
	reading := exec.Command("sleep", "600")
	reading.Dir, reading.Stdin = t.TempDir(), open
	deleteWorktree := func() protocol.DeleteWorktreeResultMessage {
		return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: linked},
			protocol.EventDeleteWorktreeResult, func(protocol.DeleteWorktreeResultMessage) bool { return true })
	}
	keptWhileRunning := func(process *exec.Cmd, afterStart func() error) {
		t.Helper()
		if err := process.Start(); err != nil {
			t.Fatal(err)
		}
		defer func() { _ = process.Process.Kill(); _ = process.Wait() }()
		if err := afterStart(); err != nil {
			t.Fatal(err)
		}
		want := fmt.Sprintf("sleep (pid %d) works inside it", process.Process.Pid)
		refreshWorktrees(t, cli)
		w.awaitJobsSettled()
		if kept := protocol.Deref(sweepListed(t, cli, realRepo, real).SweepReason); !strings.Contains(kept, want) {
			t.Errorf("the sweep kept the worktree saying %q; want %q", kept, want)
		}
		if refused := deleteWorktree(); refused.Success || !strings.Contains(protocol.Deref(refused.Error), want) {
			t.Errorf("deleting the worktree = %+v (%s); want it kept, naming %q", refused, protocol.Deref(refused.Error), want)
		}
	}

	keptWhileRunning(reading, func() error { return errors.Join(open.Close(), os.Remove(open.Name())) })
	keptWhileRunning(inside, func() error { return nil })
	if deleted := deleteWorktree(); !deleted.Success {
		t.Errorf("deleting the worktree nothing uses any more failed: %s", protocol.Deref(deleted.Error))
	}
}

func TestTheSweepKeepsAWorktreeAProcessWorksInButNotOneOnlyGitsFileWatcherWatches(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	busy := createWorktree(t, app, shop, "feat-busy")
	watched := createWorktree(t, app, shop, "feat-watched")
	worker := exec.Command("sleep", "600")
	worker.Dir = busy
	if err := worker.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = worker.Process.Kill(); _ = worker.Wait() })
	if runtime.GOOS == "darwin" {
		runGit(t, watched, "fsmonitor--daemon", "start")
		t.Cleanup(func() { _ = exec.Command("git", "-C", watched, "fsmonitor--daemon", "stop").Run() })
	}

	refreshWorktrees(t, cli)
	kept := sweepAwaitState(app, busy, func(wt protocol.Worktree) bool { return protocol.Deref(wt.SweepStatus) == "kept_in_use" })
	if want := fmt.Sprintf("sleep (pid %d) works inside it", worker.Process.Pid); !strings.Contains(protocol.Deref(kept.SweepReason), want) {
		t.Errorf("the sweep kept the busy worktree saying %q; want %q", protocol.Deref(kept.SweepReason), want)
	}
	if swept := sweepAwaitSwept(app, watched); swept.Action != "removed" {
		t.Errorf("the sweep recorded %s (%s) for the worktree only git's file watcher was in; want it removed", swept.Action, protocol.Deref(swept.Reason))
	}
	w.awaitJobsSettled()
	if _, err := os.Stat(busy); err != nil {
		t.Errorf("the sweep removed the worktree sleep works in: %v", err)
	}
	if _, err := os.Stat(watched); !os.IsNotExist(err) {
		t.Errorf("the watched worktree is still on disk: %v", err)
	}
}

func TestAPreviewCountsWhatASetupPluginRecreatesAndKeepsWhatItCannotSave(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo, env := depsRepo(t)
	plugin := connectPlugin(t, w, "deps", setupSurfaces...)
	path := createSetUpWorktree(t, app, plugin, repo, "feat/deps", env)
	previewCommit(t, path, 20*24*time.Hour)
	previewAge(t, path, 20*24*time.Hour)

	for _, row := range []struct {
		name    string
		capture pluginCaptured
		action  protocol.WorktreeRemovalAction
		reason  string
	}{
		{"the plugin copies .env back", pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: "node_modules"}, {Path: ".env", From: env}}}, "idle", "past the 7 days idle window"},
		{"the plugin recreates only node_modules", pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: "node_modules"}}}, "keep", "ignored .env may hold files no build or plugin recreates"},
		{"the plugin declines", pluginCaptured{Status: "decline"}, "keep", "plugin deps set it up and declined to save its setup"},
	} {
		previewed := make(chan *protocol.WorktreeRemovalPreview, 1)
		go func() {
			preview, err := cli.WorktreeRemovalPreview()
			if err != nil {
				t.Error(err)
			}
			previewed <- preview
		}()
		var asked pluginWorktreeSetup
		plugin.answer(plugin.expect("worktree.capture", &asked), row.capture)
		got := previewByPath(<-previewed)[path]
		if asked.Path != path || got.Action != row.action || !strings.Contains(strings.Join(got.Reasons, "; "), row.reason) {
			t.Errorf("when %s the preview asked capture for %s and decided %s %q; want %s, saying %q", row.name, asked.Path, got.Action, got.Reasons, row.action, row.reason)
		}
	}
	if _, err := os.Stat(filepath.Join(path, ".env")); err != nil {
		t.Errorf("the preview changed the worktree: %v", err)
	}
}
