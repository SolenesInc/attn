package daemon_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestLaunchWorktreeAfterCreateHookHoldsCheckoutLease(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, deleter := w.App(), w.App()
	repo := newRepo(t, "shop-hook-lease")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	claimWaited := w.PauseEvery(pausepoint.WorktreeClaimAwaited)
	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "feat-hook-lease"})

	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)

	deleteDone := make(chan protocol.DeleteWorktreeResultMessage, 1)
	go func() {
		deleteDone <- deleteWorktreeAs(deleter, created.Path, "")
	}()

	deleteFinished := make(chan struct{})
	var deleteResult protocol.DeleteWorktreeResultMessage
	go func() {
		defer close(deleteFinished)
		deleteResult = <-deleteDone
	}()

	waited := claimWaited.AwaitBefore(deleteFinished)
	if waited {
		claimWaited.Release()
	}
	deps.answer(call, map[string]any{})

	if result := awaitSpawnResult(app, id); !result.Success {
		t.Fatalf("spawn_result = %+v, want launch to succeed", result)
	}
	<-deleteFinished
	if !waited {
		t.Fatalf("delete on %s did not wait for launch after_create hook lease; delete result = %+v", created.Path, deleteResult)
	}
}

func TestCreateProviderDifferentPathExpandsCheckoutLease(t *testing.T) {
	w := newWorld(t)
	app, deleter := w.App(), w.App()
	repo := newRepo(t, "shop-provider-lease")
	altPath := filepath.Join(filepath.Dir(repo), "shop-provider-alt")
	altBranch := "alt-provider-branch"

	provider := connectPlugin(t, w, "alt-provider", "worktree.create")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	claimWaited := w.PauseEvery(pausepoint.WorktreeClaimAwaited)
	reqID := uuid.NewString()
	app.Send(protocol.CreateWorktreeMessage{
		Cmd:       protocol.CmdCreateWorktree,
		MainRepo:  repo,
		Branch:    "requested-branch",
		RequestID: protocol.Ptr(reqID),
	})

	var asked pluginWorktreeCreate
	providerCall := provider.expect("worktree.create", &asked)
	runGit(t, repo, "worktree", "add", "-q", "-b", altBranch, altPath)
	provider.answer(providerCall, pluginWorktreeAnswer{Status: "handled", Path: altPath, Branch: altBranch})

	var created pluginWorktreeCreated
	afterCall := deps.expect("worktree.after_create", &created)
	if created.Path != altPath || created.Branch != altBranch {
		t.Fatalf("after_create = %+v, want path=%s branch=%s", created, altPath, altBranch)
	}

	deleteFinished := make(chan struct{})
	var deleteResult protocol.DeleteWorktreeResultMessage
	go func() {
		defer close(deleteFinished)
		deleteResult = deleteWorktreeAs(deleter, altPath, "")
	}()

	waited := claimWaited.AwaitBefore(deleteFinished)
	if waited {
		claimWaited.Release()
	}
	deps.answer(afterCall, map[string]any{})

	createResult := testworld.Await(app, protocol.EventCreateWorktreeResult, func(m protocol.CreateWorktreeResultMessage) bool {
		return protocol.Deref(m.RequestID) == reqID
	})
	<-deleteFinished

	if !createResult.Success {
		t.Fatalf("create_worktree failed: %s", protocol.Deref(createResult.Error))
	}
	if !waited {
		t.Fatalf("delete on provider-returned path %s did not wait for expanded create lease; delete result = %+v", altPath, deleteResult)
	}
}

func TestNormalReopenRechecksBranchAvailabilityAfterAcquiringLease(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	closed := closedNestedSession(t, w.World, app, cli, repo, "feat/race-reopen")
	removeOutsideAttn(t, closed.worktree)

	claiming := w.PauseAt(pausepoint.WorktreeReturnClaiming)
	reopenErr := make(chan error, 1)
	go func() {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(closed.session)})
		reopenErr <- err
	}()

	claiming.Await()
	runGit(t, repo, "worktree", "prune")
	runGit(t, repo, "branch", "-D", "feat/race-reopen")
	claiming.Release()

	err := <-reopenErr
	if err == nil || !strings.Contains(err.Error(), "no longer available") {
		t.Fatalf("reopen after branch deleted before lease = %v; want refusal naming unavailable branch", err)
	}
}
