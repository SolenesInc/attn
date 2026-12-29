package daemon_test

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestWithIdleCleanupTheSweepSavesIdleWorkWhateverItsBranchAndKeepsWhatHoldsIt(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	idle := closedNestedSession(t, w.World, app, cli, repo, "feat/unmerged")
	caller := w.Spawn(app, fakeagent.Codex, repo)
	request := delegateFrom(caller, repo, "Keep the ledger going", fakeagent.Codex)
	request.Label = protocol.Ptr("feat/open")
	request.Checkout = delegateNewWorktree("feat/open", "main")
	open, err := cli.Delegate(request)
	if err != nil {
		t.Fatalf("dispatching: %v", err)
	}
	if _, err := cli.AgentClose(string(open.SessionID), protocol.SessionID(caller), "done for now"); err != nil {
		t.Fatalf("closing %s: %v", open.SessionID, err)
	}
	pinned := createWorktree(t, app, repo, "feat-pinned")
	sweepKeep(t, cli, pinned, true)
	live := createWorktree(t, app, repo, "feat-live")
	session := w.Spawn(app, fakeagent.Codex, live)
	dirty := createWorktree(t, app, repo, "feat-dirty")
	sweepDirty(t, dirty)

	refreshWorktrees(t, cli)
	for _, path := range []string{idle.worktree, open.Directory} {
		if swept := sweepAwaitSwept(app, path); swept.Action != "removed" || !strings.Contains(protocol.Deref(swept.Reason), "idle") {
			t.Errorf("the sweep recorded %s (%s) for %s; want it removed as idle", swept.Action, protocol.Deref(swept.Reason), filepath.Base(path))
		}
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Errorf("%s is still on disk: %v", filepath.Base(path), err)
		}
	}
	w.awaitJobsSettled()
	for _, row := range []struct{ path, status, reason string }{
		{pinned, "pinned", "kept forever"},
		{live, "kept_live_session", session},
		{dirty, "kept_dirty", "1 unfinished change"},
	} {
		got := sweepListed(t, cli, repo, row.path)
		if protocol.Deref(got.SweepStatus) != row.status || !strings.Contains(protocol.Deref(got.SweepReason), row.reason) {
			t.Errorf("%s reads %s (%s); want %s naming %q", filepath.Base(row.path), protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason), row.status, row.reason)
		}
		if _, err := os.Stat(row.path); err != nil {
			t.Errorf("the sweep removed %s: %v", filepath.Base(row.path), err)
		}
	}
	for _, branch := range []string{"feat/unmerged", "feat/open"} {
		if runGit(t, repo, "branch", "--list", branch) == "" {
			t.Errorf("branch %s is gone after the sweep", branch)
		}
	}
	notes, err := cli.SeedNotes("", open.SeedID, client.SeedNotesQuery{Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	if noted := countNotes(notes.Notes, "attn removed the worktree "+open.Directory); noted != 1 {
		t.Errorf("seed %s holds %d notes of the removal; want 1: %+v", open.SeedID, noted, notes.Notes)
	}

	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(idle.session)}); err != nil {
		t.Fatalf("reopen: %v", err)
	}
	if resumed := w.Launched(idle.session); resumed.Cwd != idle.cwd || resumed.ConversationID != idle.conversation {
		t.Errorf("resumed in %s on %s; want %s on %s", resumed.Cwd, resumed.ConversationID, idle.cwd, idle.conversation)
	}
	if body, err := os.ReadFile(filepath.Join(idle.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("web/app.txt came back as %q, %v", body, err)
	}
	preview, err := cli.WorktreeRemovalPreview()
	if err != nil {
		t.Fatal(err)
	}
	back := previewByPath(preview)[idle.worktree]
	if used, err := time.Parse(time.RFC3339, protocol.Deref(back.LastUseAt)); err != nil || time.Since(used) > time.Minute {
		t.Errorf("the restored worktree was last used at %q (%v); want the restore to count as use", protocol.Deref(back.LastUseAt), err)
	}
}

func TestTurningIdleCleanupOffKeepsUnmergedWorkAndAWorktreeItSavedStillComesBack(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	idle := closedNestedSession(t, w.World, app, cli, repo, "feat/unmerged")
	sweepTracks(t, app, cli, repo)

	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if got := sweepListed(t, cli, repo, idle.worktree); protocol.Deref(got.SweepStatus) != "kept_unmerged" {
		t.Errorf("with idle cleanup off the unmerged worktree reads %s (%s); want kept_unmerged", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}

	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	setSetting(t, app, "worktree_sweep_enabled", "false")
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if got := sweepListed(t, cli, repo, idle.worktree); protocol.Deref(got.SweepStatus) != "scheduled" || !strings.Contains(protocol.Deref(got.SweepReason), "the sweep is off") {
		t.Errorf("with the sweep off the idle worktree reads %s (%s); want it scheduled while the sweep is off", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}

	setSetting(t, app, "worktree_sweep_enabled", "true")
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, idle.worktree); swept.Action != "removed" {
		t.Fatalf("the sweep recorded %s; want the idle worktree removed", swept.Action)
	}

	setSetting(t, app, "idle_worktree_cleanup_enabled", "false")
	setSetting(t, app, "worktree_sweep_enabled", "false")
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(idle.session)}); err != nil {
		t.Fatalf("reopen with cleanup off: %v", err)
	}
	if body, err := os.ReadFile(filepath.Join(idle.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("with cleanup off web/app.txt came back as %q, %v", body, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the return = %v, want none", refs)
	}
}

func TestTheFirstCleanupOnAMachineTellsTheUserOnceAndLeavesTimeToKeepAWorktree(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	t.Setenv("ATTN_WORKTREE_SWEEP_NOTICE_DAYS", "3")
	w.start()
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if early := cleanupNotices(app); len(early) != 0 {
		t.Fatalf("with no idle worktree the user was told %+v; want nothing", early)
	}
	goes := closedNestedSession(t, w.World, app, cli, repo, "feat/goes")
	stays := closedNestedSession(t, w.World, app, cli, repo, "feat/stays")
	landed := createWorktree(t, app, repo, "feat-landed")

	for range 2 {
		refreshWorktrees(t, cli)
		w.awaitJobsSettled()
		if _, err := os.Stat(landed); !os.IsNotExist(err) {
			got := sweepListed(t, cli, repo, landed)
			t.Errorf("the merged worktree waits too: %s (%s, %v)", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason), err)
		}
		told := cleanupNotices(app)
		if len(told) != 1 || !cleanupStarts.MatchString(told[0].Body) || !strings.Contains(told[0].Body, "2 worktrees qualify") {
			t.Fatalf("before the first cleanup the user was told %+v; want one notification that counts the 2 unmerged ones", told)
		}
		for _, idle := range []savedWorktree{goes, stays} {
			got := sweepListed(t, cli, repo, idle.worktree)
			if protocol.Deref(got.SweepStatus) != "scheduled" || !cleanupStarts.MatchString(protocol.Deref(got.SweepReason)) {
				t.Errorf("%s reads %s (%s); want it scheduled for when cleanup starts", idle.branch, protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
			}
			if _, err := os.Stat(idle.worktree); err != nil {
				t.Errorf("%s went before the time the user was given: %v", idle.branch, err)
			}
		}
	}

	sweepKeep(t, cli, stays.worktree, true)
	w.advance(3 * 24 * time.Hour)
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, goes.worktree); swept.Action != "removed" {
		t.Errorf("once the time was up the sweep recorded %s (%s); want the worktree removed", swept.Action, protocol.Deref(swept.Reason))
	}
	w.awaitJobsSettled()
	if _, err := os.Stat(stays.worktree); err != nil {
		t.Errorf("the worktree the user kept is gone: %v", err)
	}
	if told := cleanupNotices(app); len(told) != 1 {
		t.Errorf("after the first cleanup the user holds %d notifications of it; want the one", len(told))
	}
}

func TestAMachineThatAlreadyRemovedIdleUnmergedWorkDoesNotWaitAgain(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w.start()
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	before := closedNestedSession(t, w.World, app, cli, repo, "feat/before")
	sweepTracks(t, app, cli, repo)
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, before.worktree); swept.Action != "removed" {
		t.Fatalf("the sweep recorded %s; want the idle worktree removed", swept.Action)
	}

	w.stop()
	t.Setenv("ATTN_WORKTREE_SWEEP_NOTICE_DAYS", "3")
	w.start()
	app, cli = w.App(), w.Client()
	after := closedNestedSession(t, w.World, app, cli, repo, "feat/after")
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if _, err := os.Stat(after.worktree); !os.IsNotExist(err) {
		got := sweepListed(t, cli, repo, after.worktree)
		t.Errorf("the next idle worktree reads %s (%s); want it removed without a new wait", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}
}

var cleanupStarts = regexp.MustCompile(`(starting on|attn can remove it after) [A-Z][a-z]+ [0-9]{1,2} at [0-9]{2}:[0-9]{2}`)

func cleanupNotices(app *testworld.Peer) []protocol.Notification {
	app.T.Helper()
	return slices.DeleteFunc(listNotifications(app).Notifications, func(n protocol.Notification) bool {
		return n.Kind != "worktree_sweep_start"
	})
}

func TestTheSweepSavesUnfinishedChangesOnlyWhenTheMachineLetsIt(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := worldOnVolumes(t, machinevitals.Disk{Path: "/", Free: 500_000_000_000})
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	idle := closedNestedSession(t, w.World, app, cli, repo, "feat/draft")
	sweepTracks(t, app, cli, repo)
	previewWrite(t, idle.cwd, "app.txt", "staged\n")
	runGit(t, idle.cwd, "add", "app.txt")
	previewWrite(t, idle.cwd, "app.txt", "edited again\n")
	previewWrite(t, idle.cwd, "draft.txt", "unfinished\n")

	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if got := sweepListed(t, cli, repo, idle.worktree); protocol.Deref(got.SweepStatus) != "kept_dirty" {
		t.Fatalf("with the dirty switch off the worktree reads %s (%s); want kept_dirty", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}

	setSetting(t, app, "worktree_sweep_dirty_enabled", "true")
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if _, err := os.Stat(idle.worktree); !os.IsNotExist(err) {
		got := sweepListed(t, cli, repo, idle.worktree)
		t.Fatalf("with the dirty switch on the worktree reads %s (%s); want it saved and removed", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(idle.session)}); err != nil {
		t.Fatalf("reopen: %v", err)
	}
	for name, want := range map[string]string{"app.txt": "edited again\n", "draft.txt": "unfinished\n"} {
		if body, err := os.ReadFile(filepath.Join(idle.cwd, name)); err != nil || string(body) != want {
			t.Errorf("%s came back as %q, %v; want %q", name, body, err, want)
		}
	}
	if staged := runGit(t, idle.cwd, "show", ":web/app.txt"); staged != "staged\n" {
		t.Errorf("the index came back holding %q; want the staged bytes", staged)
	}
}

func TestOnALowVolumeTheSweepRemovesOlderIdleWorkAndKeepsRecentWork(t *testing.T) {
	starved := previewVolume(t)
	w := worldOnVolumes(t, machinevitals.Disk{Path: starved, Free: 5_000_000_000})
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := previewRepo(t, starved, "deep")
	aged := func(branch string, age time.Duration) string {
		path := createWorktree(t, app, repo, branch)
		previewCommit(t, path, age)
		previewAge(t, path, age)
		return path
	}
	five := aged("feat-five", 5*24*time.Hour)
	one := aged("feat-one", 24*time.Hour)

	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, five); swept.Action != "removed" || !strings.Contains(protocol.Deref(swept.Reason), "5.0 GB free") {
		t.Errorf("the sweep recorded %s (%s) for the worktree idle 5 days; want it removed for low space", swept.Action, protocol.Deref(swept.Reason))
	}
	w.awaitJobsSettled()
	if got := sweepListed(t, cli, repo, one); protocol.Deref(got.SweepStatus) != "scheduled" || !strings.Contains(protocol.Deref(got.SweepReason), "used 1 day ago") {
		t.Errorf("the worktree used a day ago reads %s (%s); want it kept until its idle window ends", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}
	if _, err := os.Stat(one); err != nil {
		t.Errorf("the sweep removed recent work: %v", err)
	}
}

func TestAReturnWhoseStartIsDelayedIsNotRemovedAgainBeforeItStarts(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	idle := closedNestedSession(t, w.World, app, cli, repo, "feat/returning")
	sweepTracks(t, app, cli, repo)
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, idle.worktree); swept.Action != "removed" {
		t.Fatalf("the sweep recorded %s; want the idle worktree removed", swept.Action)
	}
	w.awaitJobsSettled()

	returned := w.PauseAt(pausepoint.WorktreeReturnFinished)
	reopened := make(chan error, 1)
	go func() {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(idle.session)})
		reopened <- err
	}()
	returned.Await()
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if _, err := os.Stat(filepath.Join(idle.cwd, "app.txt")); err != nil {
		t.Errorf("the sweep removed the worktree while its session was still starting: %v", err)
	}
	returned.Release()
	if err := <-reopened; err != nil {
		t.Fatalf("reopen: %v", err)
	}
	w.Launched(idle.session)

	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	if got := sweepListed(t, cli, repo, idle.worktree); protocol.Deref(got.SweepStatus) != "kept_live_session" {
		t.Errorf("once started the worktree reads %s (%s); want it kept for its live session", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}
	log, err := cli.WorktreeSweepLog(repo, 20)
	if err != nil {
		t.Fatal(err)
	}
	if removals := slices.DeleteFunc(slices.Clone(log.Entries), func(e protocol.WorktreeSweepEntry) bool { return e.Path != idle.worktree }); len(removals) != 1 {
		t.Errorf("the sweep log holds %d entries for the worktree; want the one removal: %+v", len(removals), removals)
	}
}

// worldOnVolumes starts a world whose machine reports the given volumes, with the calm load the
// default world reports.
func TestWithIdleCleanupAProcessWorkingInsideKeepsAWorktreeButOneWhosePathsCannotBeReadDoesNot(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("a process of the same user hides its working directory only on Linux, as sshd and systemd --user do")
	}
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	seen := closedNestedSession(t, w.World, app, cli, repo, "feat/seen")
	hidden := closedNestedSession(t, w.World, app, cli, repo, "feat/hidden")
	sweepTracks(t, app, cli, repo)
	worker := exec.Command("sleep", "600")
	worker.Dir = seen.worktree
	if err := worker.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = worker.Process.Kill(); _ = worker.Wait() })
	unreadable := startNonDumpable(t, hidden.worktree)
	if _, err := os.Readlink(fmt.Sprintf("/proc/%d/cwd", unreadable)); err == nil {
		t.Fatalf("the non-dumpable process's working directory is readable, so this test shows nothing")
	}

	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, hidden.worktree); swept.Action != "removed" {
		t.Errorf("the sweep recorded %s (%s) for the worktree only an unreadable process works in; want it removed", swept.Action, protocol.Deref(swept.Reason))
	}
	w.awaitJobsSettled()
	got := sweepListed(t, cli, repo, seen.worktree)
	if want := fmt.Sprintf("sleep (pid %d) works inside it", worker.Process.Pid); protocol.Deref(got.SweepStatus) != "kept_in_use" || !strings.Contains(protocol.Deref(got.SweepReason), want) {
		t.Errorf("the worktree sleep works in reads %s (%s); want kept_in_use, %q", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason), want)
	}
	if _, err := os.Stat(seen.worktree); err != nil {
		t.Errorf("the sweep removed the worktree sleep works in: %v", err)
	}
}

func TestASweepCutOffWhileReadingContentsKeepsWhatItReadAndTheNextPassReadsOnlyTheRest(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "idle_worktree_cleanup_enabled", "true")
	repo := newRepo(t, "shop")
	dirty := []string{createWorktree(t, app, repo, "feat-one"), createWorktree(t, app, repo, "feat-two")}
	for _, path := range dirty {
		sweepDirty(t, path)
	}
	w.awaitJobsSettled()

	firstRead := w.PauseAt(pausepoint.WorktreeContentsRead)
	refreshWorktrees(t, cli)
	firstRead.Await()
	if _, err := cli.SeedPlant("", "Tidy the shop", "Sweep the floor.", "", ""); err != nil {
		t.Fatalf("planting a seed while the sweep reads: %v", err)
	}
	firstRead.Release()
	w.awaitJobsSettled()
	var read, unread []string
	for _, path := range dirty {
		if got := sweepListed(t, cli, repo, path); protocol.Deref(got.SweepStatus) == "kept_dirty" && got.SweepAt != nil {
			read = append(read, path)
		} else {
			unread = append(unread, path)
		}
	}
	if len(read) != 1 {
		t.Fatalf("after the cut-off pass %d worktrees carry their contents verdict (%v); want the one it read", len(read), read)
	}

	reads := w.PauseEvery(pausepoint.WorktreeContentsRead)
	refreshWorktrees(t, cli)
	reads.Await()
	reads.Release()
	settled := make(chan struct{})
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		w.clock.AwaitIdle(ctx)
		close(settled)
	}()
	if reads.AwaitBefore(settled) {
		reads.Release()
		t.Errorf("the next pass read the contents of more than the worktree the cut-off pass left unread")
	}
	<-settled
	if got := sweepListed(t, cli, repo, unread[0]); protocol.Deref(got.SweepStatus) != "kept_dirty" {
		t.Errorf("the worktree left unread reads %s (%s); want kept_dirty", protocol.Deref(got.SweepStatus), protocol.Deref(got.SweepReason))
	}
}

// startNonDumpable starts a process of this user in dir that marks itself non-dumpable, as sshd and systemd --user
// are, so its working directory and open files cannot be read, and returns its pid once it has.
func startNonDumpable(t *testing.T, dir string) int {
	t.Helper()
	cmd := exec.Command("python3", "-c", "import ctypes, sys, time\nctypes.CDLL(None).prctl(4, 0, 0, 0, 0)\nprint('ready', flush=True)\ntime.sleep(600)")
	cmd.Dir = dir
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatalf("starting python3: %v", err)
	}
	t.Cleanup(func() { _ = cmd.Process.Kill(); _ = cmd.Wait() })
	if line, err := bufio.NewReader(out).ReadString('\n'); err != nil || line != "ready\n" {
		t.Fatalf("the non-dumpable process said %q: %v", line, err)
	}
	return cmd.Process.Pid
}

func worldOnVolumes(t *testing.T, disks ...machinevitals.Disk) *world {
	t.Helper()
	none := 0.0
	vitals, err := json.Marshal(machinevitals.Vitals{
		Capacity:        machinevitals.Capacity{Cores: 4, Memory: 64_000_000_000},
		MemoryAvailable: 32_000_000_000,
		Pressure:        machinevitals.Pressure{CPU: &none, Memory: &none, IO: &none},
		Disks:           disks,
	})
	if err != nil {
		t.Fatal(err)
	}
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	t.Setenv(machinevitals.EnvVitals, string(vitals))
	w.start()
	return w
}

// sweepTracks makes attn track the repository's worktrees, as making one there through attn does,
// with a pinned worktree the sweep leaves alone.
func sweepTracks(t *testing.T, app *testworld.Peer, cli *client.Client, repo string) {
	t.Helper()
	sweepKeep(t, cli, createWorktree(t, app, repo, "tracked"), true)
}

func countNotes(notes []protocol.SeedNote, text string) int {
	count := 0
	for _, note := range notes {
		if strings.Contains(note.Body, text) {
			count++
		}
	}
	return count
}
