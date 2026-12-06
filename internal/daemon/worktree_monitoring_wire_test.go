package daemon_test

import (
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestWorktreeMonitoringBeginsAtAnyCreationAttemptAndSurvivesItsLastCheckoutAndARestart(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	created := createWorktree(t, app, repo, "feature")
	if err := cli.DeleteWorktree(created, false); err != nil {
		t.Fatal(err)
	}
	refusedRepo := newRepo(t, "store")
	refused := testworld.Request(app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, MainRepo: refusedRepo, Branch: "main"},
		protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	if refused.Success {
		t.Fatal("creating a new branch named main succeeded even though it already exists")
	}
	w.restart()
	app, cli = w.App(), w.Client()
	externals := map[string]string{}
	for _, enrolled := range []string{repo, refusedRepo} {
		externals[enrolled] = filepath.Join(filepath.Dir(enrolled), "external")
		runGit(t, enrolled, "worktree", "add", "-b", "external", externals[enrolled])
	}
	refreshWorktrees(t, cli)
	for enrolled, external := range externals {
		observed := sweepAwaitState(app, external, func(protocol.Worktree) bool { return true })
		if observed.MainRepo != enrolled || observed.Branch != "external" || protocol.Deref(observed.Origin) != "git" {
			t.Errorf("later external checkout = %+v, want external of %s discovered from Git", observed, enrolled)
		}
	}
}

func TestBrowsingARepositoryReadsFreshGitWithoutEnrollingIt(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	unknown := newRepo(t, "unknown")
	external := filepath.Join(filepath.Dir(unknown), "external")
	runGit(t, unknown, "worktree", "add", "-b", "external", external)
	info := testworld.Request(app, protocol.GetRepoInfoMessage{Cmd: protocol.CmdGetRepoInfo, Repo: unknown},
		protocol.EventGetRepoInfoResult, func(protocol.GetRepoInfoResultMessage) bool { return true })
	if !info.Success || info.Info == nil || info.Info.CurrentBranch != "main" {
		t.Fatalf("repository query = %+v", info)
	}
	if rows := info.Info.Worktrees; len(rows) != 1 || rows[0].Path != external || rows[0].Branch != "external" || rows[0].CreatedAt != nil {
		t.Errorf("query = %+v, want fresh external checkout without an invented creation date", rows)
	}
	if tracked, err := cli.WorktreeList(unknown, 0); err != nil || len(tracked.Worktrees) != 0 {
		t.Fatalf("browsing registered worktrees: %+v, %v", tracked, err)
	}

	known := newRepo(t, "known")
	witness := createWorktree(t, app, known, "witness")
	refreshWorktrees(t, cli)
	sweepAwaitState(app, witness, func(protocol.Worktree) bool { return true })
	w.restart()
	if tracked, err := w.Client().WorktreeList(unknown, 0); err != nil || len(tracked.Worktrees) != 0 {
		t.Errorf("after a completed sweep and restart browsing enrolled unknown: %+v, %v", tracked, err)
	}
}
