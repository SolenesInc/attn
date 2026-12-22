package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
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
	writeFile(t, filepath.Join(repo, ".attn", "rebuildable"), "shopd\n")
	runGit(t, repo, "add", ".attn")
	runGit(t, repo, "commit", "-m", "declare what the build makes again")
	runGit(t, repo, "push", "-q", "origin", "main")
	writeFile(t, filepath.Join(repo, ".git", "info", "exclude"), "/shopd\n")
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

	halfway := closed("feat/halfway")
	writeFile(t, filepath.Join(halfway.worktree, "shopd"), "binary\n")
	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRecorded)
	<-settled
	deleteSent(halfway.worktree)()
	s.AwaitCrash()
	commit := strings.TrimSpace(runGit(t, repo, "for-each-ref", "--format=%(objectname)", "refs/attn/worktrees/"))
	aside := filepath.Join(filepath.Dir(halfway.worktree), "."+filepath.Base(halfway.worktree)+".attn-removing-"+commit[:12])
	if err := os.Rename(halfway.worktree, aside); err != nil {
		t.Fatal(err)
	}
	start()
	if _, err := os.Stat(aside); !os.IsNotExist(err) {
		t.Errorf("the restart left %s, which holds only what the build makes again: %v", aside, err)
	}
	reopensInPlace("halfway", halfway)

	for _, point := range []string{pausepoint.SavedCheckoutRestoring, pausepoint.SavedCheckoutRestored} {
		saved := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/"+point)
		crashAt(point, reopenSent(saved.session))
		reopensInPlace(point, saved)
	}

	removed := closed("feat/removed")
	notes := filepath.Join(removed.cwd, "notes.txt")
	writeFile(t, notes, "unfinished\n")
	preview := deleteWorktreeAs(s.App(), removed.worktree, "")
	if preview.Unsaved == nil {
		t.Fatalf("deleting the dirty worktree = %+v; want a preview", preview)
	}
	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRemoved)
	<-settled
	s.App().Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: removed.worktree, SaveChanges: protocol.Ptr(preview.Unsaved.Token)})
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
	if body, err := os.ReadFile(notes); err != nil || string(body) != "unfinished\n" {
		t.Errorf("the unfinished file came back as %q, %v", body, err)
	}
}

func TestARestoreCutOffBeforeItsPluginSetItUpIsTakenBackOutAndReplayedOnUse(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex, fakeagent.Plug))
	s.HookWorktreesWithPlug()
	s.RestoreWorktreesWithPlug()
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/plugged")
	if calls := s.PlugWorktreeHookCalls(); len(calls) != 1 || calls[0].Surface != "worktree.capture" || calls[0].Path != saved.worktree {
		t.Fatalf("plug was asked %+v by the delete, want one worktree.capture of %s", calls, saved.worktree)
	}

	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRestored)
	<-settled
	cli := s.Client()
	go func() {
		_, _ = cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)})
	}()
	s.AwaitCrash()
	s.Start()
	<-settled
	if _, err := os.Stat(saved.worktree); !os.IsNotExist(err) {
		t.Errorf("the restore cut off before plug set it up left %s after the restart: %v", saved.worktree, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs after the restart = %v, want the generation still saved", refs)
	}

	if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
		t.Fatalf("reopen after the restart: %v", err)
	}
	if resumed := s.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
	calls := s.PlugWorktreeHookCalls()
	if last := calls[len(calls)-1]; last.Surface != "worktree.restore" || last.Path != saved.worktree || last.Branch != "feat/plugged" {
		t.Errorf("plug was last asked %+v, want worktree.restore of %s on feat/plugged", last, saved.worktree)
	}
	if body, err := os.ReadFile(filepath.Join(saved.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("web/app.txt came back as %q, %v", body, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the reopen = %v, want none", refs)
	}

	released := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/released")
	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutReleased)
	<-settled
	cli = s.Client()
	go func() {
		_, _ = cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(released.session)})
	}()
	s.AwaitCrash()
	writeFile(t, filepath.Join(released.cwd, "notes.txt"), "work after the restore\n")
	s.Start()
	<-settled
	if body, err := os.ReadFile(filepath.Join(released.cwd, "notes.txt")); err != nil || string(body) != "work after the restore\n" {
		t.Errorf("a restore that finished before the crash was taken back out at startup: notes.txt is %q, %v", body, err)
	}
	if _, listed := pluginWorktreeListedOn(s.App(), repo, released.worktree); !listed {
		t.Errorf("the finished restore at %s is not listed after the restart", released.worktree)
	}
}

func TestARestoreLeftHalfDoneByACrashComesBackOnRestoreOnceItsPathIsFree(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/stuck")
	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRestored)
	<-settled
	s.App().Send(protocol.WorktreeRestoreMessage{Cmd: protocol.CmdWorktreeRestore, Path: saved.worktree})
	s.AwaitCrash()
	writeFile(t, filepath.Join(saved.cwd, "app.txt"), "changed while attn was down\n")
	s.Start()
	<-settled

	stuck := savedAt(listWorktrees(s.App(), repo), saved.worktree)
	if stuck == nil || stuck.Recovery == nil || !strings.Contains(protocol.Deref(stuck.Recovery.Problem), "stopped partway") ||
		!slices.Equal(stuck.Recovery.Actions, []protocol.WorktreeRecoveryAction{protocol.WorktreeRecoveryActionRestore, protocol.WorktreeRecoveryActionDiscard}) {
		t.Fatalf("the list after the restart shows %+v; want the restore that stopped partway with restore and discard", stuck)
	}
	if taken := restoreWorktree(s.App(), saved.worktree); taken.Success {
		t.Fatalf("restoring over the half-done checkout succeeded; want it refused while the path is taken")
	}
	aside := saved.worktree + "-aside"
	runGit(t, repo, "worktree", "move", saved.worktree, aside)
	runGit(t, aside, "switch", "--detach")

	if restored := restoreWorktree(s.App(), saved.worktree); !restored.Success {
		t.Fatalf("restoring once the path is free failed: %s", protocol.Deref(restored.Error))
	}
	if body, err := os.ReadFile(filepath.Join(saved.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("the restored worktree holds %q, %v; want what attn saved", body, err)
	}
	if body, err := os.ReadFile(filepath.Join(aside, strings.TrimPrefix(saved.cwd, saved.worktree), "app.txt")); err != nil || string(body) != "changed while attn was down\n" {
		t.Errorf("the half-done checkout moved aside holds %q, %v; want it untouched", body, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the restore = %v, want none", refs)
	}
}

func TestANonPluginRestoreCutOffAfterRefReleaseFinishesCleanlyOnRestart(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/nonplugin-released")

	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutReleased)
	<-settled
	cli := s.Client()
	go func() {
		_, _ = cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)})
	}()
	s.AwaitCrash()

	writeFile(t, filepath.Join(saved.cwd, "after-release.txt"), "written while down\n")
	s.Start()
	<-settled

	if body, err := os.ReadFile(filepath.Join(saved.cwd, "after-release.txt")); err != nil || string(body) != "written while down\n" {
		t.Fatalf("after-release.txt = %q, %v; want preserved", body, err)
	}
	listed := listWorktrees(s.App(), repo)
	if stuck := savedAt(listed, saved.worktree); stuck != nil {
		t.Fatalf("saved row after restart = %+v; want forgotten after ref release", stuck)
	}
	if !slices.Contains(worktreeCreatePaths(listed.Worktrees), saved.worktree) {
		t.Errorf("worktree %s not listed after finishing restore on restart: %+v", saved.worktree, listed.Worktrees)
	}
	if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
		t.Fatalf("reopen after non-plugin SavedCheckoutReleased restart: %v", err)
	}
	if resumed := s.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
}

func TestStartupSettleDoesNotForceDeleteModifiedOrFailedPluginRestores(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex, fakeagent.Plug))
	s.HookWorktreesWithPlug()
	s.RestoreWorktreesWithPlug()
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	repo := reopenRepoWithOrigin(t)

	modified := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/plug-modified")
	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRestored)
	<-settled
	cli := s.Client()
	go func() {
		_, _ = cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(modified.session)})
	}()
	s.AwaitCrash()

	writeFile(t, filepath.Join(modified.cwd, "user-edit.txt"), "keep my edits\n")
	s.Start()
	<-settled

	if body, err := os.ReadFile(filepath.Join(modified.cwd, "user-edit.txt")); err != nil || string(body) != "keep my edits\n" {
		t.Fatalf("startup settle wiped modified plugin restore: user-edit.txt = %q, %v", body, err)
	}
	if row := savedAt(listWorktrees(s.App(), repo), modified.worktree); row == nil || row.Phase != protocol.SavedWorktreePhaseRestoring {
		t.Fatalf("modified plugin restore row after restart = %+v; want restoring for explicit recovery", row)
	}

	failed := savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/plug-failed")
	stopBreaking := breakRestoreVerification(t, repo)
	if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(failed.session)}); err == nil {
		t.Fatalf("restore with stray file succeeded; want failure leaving row.Failure set")
	}
	stopBreaking()
	if err := os.Remove(filepath.Join(failed.worktree, "stray.txt")); err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}

	s.Stop()
	s.Start()
	<-settled

	if body, err := os.ReadFile(filepath.Join(failed.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Fatalf("startup settle force-deleted failed plugin restore: app.txt = %q, %v", body, err)
	}
	if row := savedAt(listWorktrees(s.App(), repo), failed.worktree); row == nil || row.Phase != protocol.SavedWorktreePhaseRestoring || row.Recovery == nil || protocol.Deref(row.Recovery.Failure) == "" {
		t.Fatalf("failed plugin restore row after restart = %+v; want restoring with recorded failure preserved", row)
	}
}

func TestRestoringOlderGenerationRefusesWhileNewerSaveAtSamePathIsSettling(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	repo := reopenRepoWithOrigin(t)
	app := s.App()
	path := createWorktree(t, app, repo, "feat/gen-a")
	sessionA := s.Spawn(app, fakeagent.Codex, path)
	takeTurn(app, s.Launched(sessionA), sessionA)
	closeSession(t, s.Client(), sessionA, "done")
	awaitClosed(app, sessionA)
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("delete branch A: %+v", deleted)
	}
	listed := listWorktrees(app, repo)
	genA := savedAt(listed, path)
	if genA == nil || genA.Generation == "" {
		t.Fatalf("saved row for branch A = %+v; want generation", genA)
	}

	runGit(t, repo, "worktree", "add", "-q", "-b", "feat/gen-b", path)
	refreshWorktrees(t, s.Client())
	sweepAwaitState(app, path, func(wt protocol.Worktree) bool { return wt.Branch == "feat/gen-b" })
	writeFile(t, filepath.Join(path, "wip.txt"), "b-unfinished\n")
	refused := deleteWorktreeAs(app, path, "")
	if refused.Success || refused.Unsaved == nil {
		t.Fatalf("dirty delete of branch B = %+v; want unsaved consent token", refused)
	}

	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRemoved)
	<-settled
	s.App().Send(protocol.DeleteWorktreeMessage{
		Cmd:         protocol.CmdDeleteWorktree,
		Path:        path,
		SaveChanges: protocol.Ptr(refused.Unsaved.Token),
	})
	s.AwaitCrash()

	if refs := savedCheckoutRefs(t, repo); len(refs) != 2 {
		t.Fatalf("saved refs before startup recovery = %v; want 2 (A and B)", refs)
	}

	held := s.PauseAt(pausepoint.DaemonStartupRecovery)
	s.StartHeldAt(held)

	err := s.Client().WorktreeRestore(path, genA.Generation)
	if err == nil || !strings.Contains(err.Error(), "still settling") {
		held.Release()
		t.Fatalf("restoring older generation A while newer save B is settling = %v; want settling refusal", err)
	}
	held.Release()
	<-settled

	if refs := savedCheckoutRefs(t, repo); len(refs) != 2 {
		t.Fatalf("saved refs after startup recovery = %v; want both A and B preserved", refs)
	}
	var genB string
	for _, row := range listWorktrees(s.App(), repo).Saved {
		if row.Path == path && row.Branch == "feat/gen-b" {
			genB = row.Generation
		}
	}
	if genB == "" {
		t.Fatalf("branch B saved row missing after startup recovery: %+v", listWorktrees(s.App(), repo).Saved)
	}
	if err := s.Client().WorktreeRestore(path, genB); err != nil {
		t.Fatalf("restoring branch B after recovery failed: %v", err)
	}
	if body, err := os.ReadFile(filepath.Join(path, "wip.txt")); err != nil || string(body) != "b-unfinished\n" {
		t.Fatalf("branch B wip.txt = %q, %v; want unfinished work preserved", body, err)
	}
}

func TestRestoringAnotherGenerationClearsInterruptedRestoreAtSamePath(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	repo := reopenRepoWithOrigin(t)
	app := s.App()
	path := createWorktree(t, app, repo, "feat/other-a")
	sessionA := s.Spawn(app, fakeagent.Codex, path)
	takeTurn(app, s.Launched(sessionA), sessionA)
	closeSession(t, s.Client(), sessionA, "done")
	awaitClosed(app, sessionA)
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("delete branch A: %+v", deleted)
	}
	genA := savedAt(listWorktrees(app, repo), path)
	if genA == nil {
		t.Fatal("missing saved row for branch A")
	}

	runGit(t, repo, "worktree", "add", "-q", "-b", "feat/other-b", path)
	refreshWorktrees(t, s.Client())
	sweepAwaitState(app, path, func(wt protocol.Worktree) bool { return wt.Branch == "feat/other-b" })
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("delete branch B: %+v", deleted)
	}
	var genB string
	for _, row := range listWorktrees(app, repo).Saved {
		if row.Path == path && row.Branch == "feat/other-b" {
			genB = row.Generation
		}
	}
	if genB == "" {
		t.Fatal("missing saved row for branch B")
	}

	stopBreaking := breakRestoreVerification(t, repo)
	if err := s.Client().WorktreeRestore(path, genB); err == nil {
		stopBreaking()
		t.Fatal("expected restore of branch B to fail verification")
	}
	stopBreaking()
	runGit(t, repo, "worktree", "remove", "--force", path)

	if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(sessionA)}); err != nil {
		t.Fatalf("directly reopening session A after freeing interrupted branch B path failed: %v", err)
	}
	takeTurn(app, s.Launched(sessionA), sessionA)
	for _, row := range listWorktrees(app, repo).Saved {
		if row.Generation == genB && row.Phase != protocol.SavedWorktreePhaseSaved {
			t.Fatalf("interrupted branch B row phase = %q; want saved after direct resume of session A", row.Phase)
		}
	}

	closeSession(t, s.Client(), sessionA, "done again")
	awaitClosed(app, sessionA)
	if deleted := deleteWorktreeAs(app, path, ""); !deleted.Success {
		t.Fatalf("re-delete branch A: %+v", deleted)
	}
	var genA2 string
	for _, row := range listWorktrees(app, repo).Saved {
		if row.Path == path && row.Branch == "feat/other-a" {
			genA2 = row.Generation
		}
	}
	if genA2 == "" {
		t.Fatal("missing re-saved row for branch A")
	}

	stopBreaking = breakRestoreVerification(t, repo)
	if err := s.Client().WorktreeRestore(path, genB); err == nil {
		stopBreaking()
		t.Fatal("expected second restore of branch B to fail verification")
	}
	stopBreaking()
	runGit(t, repo, "worktree", "remove", "--force", path)

	if err := s.Client().WorktreeRestore(path, genA2); err != nil {
		t.Fatalf("explicitly restoring branch A after freeing path failed: %v", err)
	}
	for _, row := range listWorktrees(app, repo).Saved {
		if row.Generation == genB && row.Phase != protocol.SavedWorktreePhaseSaved {
			t.Fatalf("interrupted branch B row phase = %q; want saved after restoring branch A", row.Phase)
		}
	}
	if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(sessionA)}); err != nil {
		t.Fatalf("reopening session A after explicit restore of branch A failed: %v", err)
	}
	s.Launched(sessionA)
}

func TestASavedWorktreeStaysWithTheProfileItWasSavedForAcrossARestart(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	real, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(t.TempDir(), "code")
	if err := os.Symlink(real, link); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(real, "shop"), 0o755); err != nil {
		t.Fatal(err)
	}
	runGit(t, filepath.Join(real, "shop"), "init", "-b", "main")
	commitFile(t, filepath.Join(real, "shop"), "README.md", "shop\n")
	repo := filepath.Join(link, "shop")
	app := s.App()
	side := createProfile(app, "Side").ID
	linked := filepath.Join(link, "shop--feat-linked")
	runGit(t, repo, "worktree", "add", "-b", "feat-linked", linked)
	s.World.Launched(s.World.Spawn(app, fakeagent.Codex, linked))
	if deleted := deleteWorktreeAs(app, linked, ""); !deleted.Success {
		t.Fatalf("deleting the worktree worked in through a symlink failed: %s", protocol.Deref(deleted.Error))
	}
	unworked := filepath.Join(link, "shop--feat-unworked")
	runGit(t, repo, "worktree", "add", "-b", "feat-unworked", unworked)
	if deleted := deleteWorktreeAs(app, unworked, ""); !deleted.Success {
		t.Fatalf("deleting the worktree no session worked in failed: %s", protocol.Deref(deleted.Error))
	}
	s.Stop()
	s.Start()
	<-settled

	app, other := s.App(), s.World.AppOn(side)
	mine, theirs := listWorktrees(app, repo), listWorktrees(other, repo)
	if len(mine.Saved) != 2 || len(theirs.Saved) != 0 {
		t.Fatalf("after the restart the profiles list %d and %d saved worktrees; want owner to see 2 and other to see 0", len(mine.Saved), len(theirs.Saved))
	}
	for _, saved := range mine.Saved {
		if restored := restoreWorktree(other, saved.Path); restored.Success || restored.ReasonKind != "unauthorized" {
			t.Errorf("another profile restoring %s = %+v; want an unauthorized refusal", saved.Path, restored)
		}
		if discarded := discardWorktree(other, saved.Path, ""); discarded.ReasonKind != "unauthorized" || discarded.Loss != nil {
			t.Errorf("another profile discarding %s = %+v; want an unauthorized refusal without the loss", saved.Path, discarded)
		}
	}
	for _, saved := range mine.Saved {
		if saved.Recovery == nil || !slices.Contains(saved.Recovery.Actions, protocol.WorktreeRecoveryActionRestore) {
			t.Errorf("the profile that deleted %s sees %+v; want its recovery with restore", saved.Path, saved.Recovery)
		}
	}
	for _, saved := range mine.Saved {
		if restored := restoreWorktree(app, saved.Path); !restored.Success {
			t.Errorf("restoring %s as the profile it was saved for failed: %s", saved.Path, protocol.Deref(restored.Error))
		}
	}
}

func TestASweepRemovalCutOffByACrashNotesItsSeedAndLogsItOnce(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.Vars = append(s.Vars, "ATTN_WORKTREE_SWEEP_IDLE_DAYS=0")
	settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
	s.Start()
	<-settled
	setSetting(t, s.App(), "idle_worktree_cleanup_enabled", "true")
	repo := reopenRepoWithOrigin(t)
	caller := s.Spawn(s.App(), fakeagent.Codex, repo)
	request := delegateFrom(caller, repo, "Keep the ledger going", fakeagent.Codex)
	request.Label = protocol.Ptr("feat/open")
	request.Checkout = delegateNewWorktree("feat/open", "main")
	open, err := s.Client().Delegate(request)
	if err != nil {
		t.Fatalf("dispatching: %v", err)
	}
	if _, err := s.Client().AgentClose(string(open.SessionID), protocol.SessionID(caller), "done for now"); err != nil {
		t.Fatalf("closing %s: %v", open.SessionID, err)
	}

	s.Stop()
	s.StartCrashingAt(pausepoint.SavedCheckoutRemoved)
	<-settled
	refreshWorktrees(t, s.Client())
	s.AwaitCrash()
	s.Start()
	<-settled

	if _, err := os.Stat(open.Directory); !os.IsNotExist(err) {
		t.Errorf("the worktree is back on disk after the settle: %v", err)
	}
	notes, err := s.Client().SeedNotes("", open.SeedID, client.SeedNotesQuery{Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	if noted := countNotes(notes.Notes, "the worktree "+open.Directory); noted != 1 {
		t.Errorf("seed %s holds %d notes of the removal; want 1: %+v", open.SeedID, noted, notes.Notes)
	}
	log, err := s.Client().WorktreeSweepLog(repo, 20)
	if err != nil {
		t.Fatal(err)
	}
	if entries := slices.DeleteFunc(slices.Clone(log.Entries), func(e protocol.WorktreeSweepEntry) bool { return e.Path != open.Directory }); len(entries) != 1 {
		t.Errorf("the sweep log holds %d entries for the worktree; want one removal: %+v", len(entries), entries)
	}
	if runGit(t, repo, "branch", "--list", "feat/open") == "" {
		t.Errorf("branch feat/open is gone after the settle")
	}
}

func TestUnsettledCheckoutsStillOnDiskReportSettlingDuringStartupRecovery(t *testing.T) {
	for _, tc := range []struct {
		point   string
		restore bool
	}{
		{point: pausepoint.SavedCheckoutBegun},
		{point: pausepoint.SavedCheckoutRecorded},
		{point: pausepoint.SavedCheckoutRestored, restore: true},
	} {
		t.Run(tc.point, func(t *testing.T) {
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
			settled := s.PassesOf(pausepoint.SavedCheckoutsSettled)
			s.Start()
			<-settled
			repo := reopenRepoWithOrigin(t)
			var saved savedWorktree
			if tc.restore {
				saved = savedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/"+tc.point)
			} else {
				saved = closedNestedSession(t, s.World, s.App(), s.Client(), repo, "feat/"+tc.point)
			}

			s.Stop()
			s.StartCrashingAt(tc.point)
			<-settled
			if tc.restore {
				cli := s.Client()
				go func() {
					_, _ = cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)})
				}()
			} else {
				s.App().Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: saved.worktree})
			}
			s.AwaitCrash()

			held := s.PauseAt(pausepoint.DaemonStartupRecovery)
			s.StartHeldAt(held)
			if verdict := reopenVerdict(t, s.Client(), saved.session); verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Reason), "settling") {
				t.Errorf("%s: verdict while startup settle is pending = %+v (%q); want settling refusal", tc.point, verdict, protocol.Deref(verdict.Reason))
			}
			if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err == nil || !strings.Contains(err.Error(), "settling") {
				t.Errorf("%s: reopen while startup settle is pending = %v; want settling refusal", tc.point, err)
			}
			held.Release()
			<-settled

			if _, err := s.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
				t.Fatalf("%s: reopen after startup settle: %v", tc.point, err)
			}
			if resumed := s.Launched(saved.session); resumed.Cwd != saved.cwd {
				t.Errorf("%s: resumed in %s, want %s", tc.point, resumed.Cwd, saved.cwd)
			}
		})
	}
}
