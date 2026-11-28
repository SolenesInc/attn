package daemon

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func storedWorktreesAsProtocol(storedWorktrees []*store.Worktree) []protocol.Worktree {
	protoWorktrees := make([]protocol.Worktree, len(storedWorktrees))
	for i, wt := range storedWorktrees {
		protoWorktrees[i] = protocol.Worktree{
			Path:      wt.Path,
			Branch:    wt.Branch,
			MainRepo:  wt.MainRepo,
			CreatedAt: protocol.Ptr(wt.CreatedAt.Format(time.RFC3339)),
		}
	}
	return protoWorktrees
}

func (d *Daemon) listedWorktreesAsProtocol(mainRepo string, liveWorktrees []git.WorktreeEntry) []protocol.Worktree {
	storedByPath := make(map[string]*store.Worktree)
	for _, wt := range d.store.ListWorktreesByRepo(mainRepo) {
		storedByPath[wt.Path] = wt
	}
	result := make([]protocol.Worktree, 0, len(liveWorktrees))
	for _, gwt := range liveWorktrees {
		if gwt.Path == mainRepo {
			continue
		}
		wt := protocol.Worktree{Path: gwt.Path, Branch: gwt.Branch, MainRepo: mainRepo}
		if stored := storedByPath[gwt.Path]; stored != nil {
			wt.CreatedAt = protocol.Ptr(stored.CreatedAt.Format(time.RFC3339))
		}
		result = append(result, wt)
	}
	return result
}

func (d *Daemon) doCreateWorktree(msg *protocol.CreateWorktreeMessage) (string, error) {
	result, err := Call[protocol.WorktreeCreation](context.Background(), d.router(), *msg)
	if err == nil && result.Error != nil {
		err = errors.New(*result.Error)
	}
	return result.Path, err
}

func (d *Daemon) doCreateWorktreeProtected(protection foregroundCleanupProtection, msg *protocol.CreateWorktreeMessage) (string, error) {
	mainRepo, err := d.resolveWorktreeRepository(protection.Context(), msg.MainRepo)
	if err != nil {
		return "", err
	}
	return d.createWorktreeWithHooks(protection, worktreeRequest{
		mainRepo: mainRepo, branch: msg.Branch, startingFrom: protocol.Deref(msg.StartingFrom), requestedPath: protocol.Deref(msg.Path),
	})
}

// worktreeRequest is a worktree to make in a resolved repository: a new branch from a starting
// point, or with existing a branch checked out, a remote one as its local branch.
type worktreeRequest struct {
	mainRepo      string
	branch        string
	startingFrom  string
	existing      bool
	requestedPath string
	recovering    bool
}

func (r worktreeRequest) localBranch() string {
	if r.existing {
		return strings.TrimPrefix(r.branch, "origin/")
	}
	return r.branch
}

// from is the starting point that hooks and providers hear: for an existing branch, the branch.
func (r worktreeRequest) from() string {
	if r.existing {
		return r.branch
	}
	return r.startingFrom
}

func (r worktreeRequest) path() string {
	path := r.requestedPath
	if path == "" {
		path = git.GenerateWorktreePath(r.mainRepo, r.localBranch())
	}
	return localMachine().canonicalize(path).path
}

func (r worktreeRequest) beforeCreate() worktreeCreateProviderParams {
	return beforeCreateParams(r.mainRepo, r.localBranch(), r.from(), r.requestedPath)
}

func (d *Daemon) resolveWorktreeRepository(ctx context.Context, repo string) (string, error) {
	mainRepo, err := d.resolveMainRepo(ctx, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, repo)
	if err != nil {
		return "", err
	}
	d.store.MonitorWorktreeRepository(mainRepo)
	return mainRepo, nil
}

func (d *Daemon) createWorktreeWithHooks(protection foregroundCleanupProtection, r worktreeRequest) (string, error) {
	ctx := protection.Context()
	if err := d.dispatchWorktreeHooks(ctx, worktreeBeforeCreateSurface, r.beforeCreate()); err != nil {
		return "", err
	}
	path, branch, err := d.makeWorktree(ctx, protection, r)
	if err != nil {
		return "", err
	}
	return path, d.dispatchWorktreeAfterCreateHooks(ctx, r.mainRepo, path, branch)
}

// makeWorktree makes the worktree through the first worktree.create provider that handles it, or
// else git, and registers it.
func (d *Daemon) makeWorktree(ctx context.Context, protection foregroundCleanupProtection, r worktreeRequest) (string, string, error) {
	path, branch, handled, err := d.dispatchWorktreeCreateProvider(ctx, r.mainRepo, r.localBranch(), r.from(), r.requestedPath, r.recovering)
	if err != nil {
		return "", "", err
	}
	if !handled {
		path, branch = r.path(), r.localBranch()
		err = d.gitExecution().Run(ctx, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			if r.existing {
				return checkOutWorktree(ctx, client, r.mainRepo, r.branch, path)
			}
			d.fetchStartingPoint(ctx, client, r.mainRepo, r.startingFrom)
			return client.CreateWorktreeFromPoint(ctx, r.mainRepo, r.branch, path, r.startingFrom)
		})
		if err != nil {
			return "", "", err
		}
	}
	d.registerCreatedWorktree(protection, r.mainRepo, path, branch)
	return path, branch, nil
}

func (d *Daemon) fetchStartingPoint(ctx context.Context, client *git.Client, mainRepo, startingFrom string) {
	remote, branch, ok := strings.Cut(startingFrom, "/")
	if !ok {
		return
	}
	if remotes, err := client.ListRemotes(ctx, mainRepo); err != nil || !slices.Contains(remotes, remote) {
		return
	}
	if err := client.FetchRemoteBranch(ctx, mainRepo, remote, branch); err != nil {
		d.logf("Warning: could not fetch %s before creating worktree: %v", startingFrom, err)
	}
}

func checkOutWorktree(ctx context.Context, client *git.Client, mainRepo, branch, path string) error {
	if err := client.PruneWorktrees(ctx, mainRepo); err != nil {
		return err
	}
	if strings.HasPrefix(branch, "origin/") {
		_, err := client.CreateWorktreeFromRemoteBranch(ctx, mainRepo, branch, path)
		return err
	}
	return client.CreateWorktreeFromBranch(ctx, mainRepo, branch, path)
}

func (d *Daemon) registerCreatedWorktree(_ foregroundCleanupProtection, mainRepo, path, branch string) {
	wt := &store.Worktree{
		Path:      path,
		Branch:    branch,
		MainRepo:  mainRepo,
		CreatedAt: time.Now(),
	}
	d.store.AddWorktree(wt)

	d.publishFact(FactWorktreeCreated, wt.Path, protocol.Worktree{
		Path:      wt.Path,
		Branch:    wt.Branch,
		MainRepo:  wt.MainRepo,
		CreatedAt: protocol.Ptr(wt.CreatedAt.Format(time.RFC3339)),
	})
}

func (d *Daemon) readWorktreeFromGit(ctx context.Context, path string) *store.Worktree {
	type discovery struct {
		mainRepo string
		entries  []git.WorktreeEntry
	}
	result, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (discovery, error) {
		root, rootErr := client.GetRepoRoot(ctx, path)
		if rootErr != nil {
			return discovery{}, rootErr
		}
		mainRepo := client.ResolveMainRepoPath(ctx, root)
		entries, listErr := client.ObserveLiveWorktrees(ctx, mainRepo)
		return discovery{mainRepo: mainRepo, entries: entries}, listErr
	})
	if err != nil || result.mainRepo == "" {
		return nil
	}

	for _, gwt := range result.entries {
		if gwt.Path == path {
			d.logf("Found worktree in Git: %s (branch: %s, main: %s)", path, gwt.Branch, result.mainRepo)
			return &store.Worktree{
				Path:     gwt.Path,
				Branch:   gwt.Branch,
				MainRepo: result.mainRepo,
			}
		}
	}

	return nil
}

type deleteWorktreeOptions struct {
	Force         bool
	RemovalAction string
	RemovalReason string
}

type deleteWorktreeFailureKind string

const (
	deleteWorktreeFailureDirtyWorktree deleteWorktreeFailureKind = "dirty_worktree"
	deleteWorktreeFailureProviderError deleteWorktreeFailureKind = "provider_error"
	deleteWorktreeFailureNotFound      deleteWorktreeFailureKind = "not_found"
	deleteWorktreeFailureGitError      deleteWorktreeFailureKind = "git_error"
)

type deleteWorktreeError struct {
	err       error
	kind      deleteWorktreeFailureKind
	forceable bool
}

func (e *deleteWorktreeError) Error() string {
	return e.err.Error()
}

func (e *deleteWorktreeError) Unwrap() error {
	return e.err
}

func (d *Daemon) doDeleteWorktree(path string, opts deleteWorktreeOptions) error {
	return d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		return d.doDeleteWorktreeProtected(protection, path, opts)
	})
}

func (d *Daemon) doDeleteWorktreeProtected(protection foregroundCleanupProtection, path string, opts deleteWorktreeOptions) (err error) {
	path = localMachine().canonicalize(path).path
	finishOperation := d.beginGitOperation(protocol.GitOperationKindDeleteWorktree, path)
	defer func() {
		finishOperation(err)
	}()

	wt := d.store.GetWorktree(path)
	if wt == nil {
		wt = d.readWorktreeFromGit(protection.Context(), path)
		if wt == nil {
			if _, statErr := os.Stat(path); os.IsNotExist(statErr) {
				d.logf("Worktree %s doesn't exist and not in registry, treating as already deleted", path)
				d.publishFact(FactWorktreeDeleted, path, nil)
				if _, err := Call[struct{}](protection.Context(), d.router(), protocol.WorktreeRemovedMessage{Cmd: protocol.CmdWorktreeRemoved, Path: path}); err != nil {
					return &deleteWorktreeError{err: fmt.Errorf("worktree %s is gone, but closing its sessions failed: %w", path, err), kind: deleteWorktreeFailureGitError}
				}
				return nil
			}
			return &deleteWorktreeError{
				err:  &worktreeNotFoundError{path: path},
				kind: deleteWorktreeFailureNotFound,
			}
		}
	}

	if failure := d.removeWorktreeCheckout(protection, wt, opts); failure != nil {
		switch {
		case failure.unclassified:
			return &deleteWorktreeError{err: failure.err, kind: deleteWorktreeFailureGitError}
		case failure.fromProvider:
			return d.classifyDeleteWorktreeProviderError(path, opts.Force, failure.err)
		}
		return d.classifyDeleteWorktreeGitError(path, opts.Force, failure.err)
	}
	d.recordWorktreeRemoval(wt, opts, time.Now())
	return nil
}

type removalFailure struct {
	err          error
	fromProvider bool
	unclassified bool
}

func (d *Daemon) removeWorktreeCheckout(protection worktreeCleanupProtection, wt *store.Worktree, opts deleteWorktreeOptions) *removalFailure {
	plan, err := Call[protocol.WorktreeRemovalPlan](protection.Context(), d.router(), protocol.WorktreeRemovalPrepareMessage{
		Cmd: protocol.CmdWorktreeRemovalPrepare, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch,
	})
	if err != nil {
		return &removalFailure{err: fmt.Errorf("worktree %s was left in place: %w", wt.Path, err), unclassified: true}
	}
	handled, providerErr := d.dispatchWorktreeDeleteProvider(wt.MainRepo, wt.Path, wt.Branch, opts.Force)
	switch {
	case !handled && providerErr == nil:
		deleteErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			if err := client.DeleteWorktree(ctx, wt.MainRepo, wt.Path, opts.Force); err != nil {
				return err
			}
			d.deleteWorktreeBranch(ctx, client, wt.MainRepo, wt.Branch, plan.KeepBranch)
			return nil
		})
		if deleteErr != nil {
			return &removalFailure{err: deleteErr}
		}
	default:
		if !d.worktreeDeletionHappened(protection.Context(), wt.MainRepo, wt.Path) {
			if providerErr == nil {
				providerErr = errors.New("worktree delete provider reported success but the worktree still exists")
			}
			return &removalFailure{err: providerErr, fromProvider: true}
		}
		if err := d.settleProviderRemovedWorktree(protection.Context(), wt.MainRepo, wt.Branch, plan.KeepBranch); err != nil {
			return &removalFailure{err: err}
		}
	}
	return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, opts)
}

func (d *Daemon) prepareWorktreeRemovalHere(ctx context.Context, msg protocol.WorktreeRemovalPrepareMessage) (protocol.WorktreeRemovalPlan, error) {
	target := d.originPlace(ctx)
	d.captureGardenExecutionsInDirectory(target, msg.Path)
	seeds, err := d.seedsForWorktree(target, &store.Worktree{Path: msg.Path, MainRepo: msg.MainRepo, Branch: msg.Branch})
	if err != nil {
		return protocol.WorktreeRemovalPlan{}, err
	}
	return protocol.WorktreeRemovalPlan{
		Seeds:      seeds,
		KeepBranch: d.gardenKeepsBranch(target, msg.MainRepo, msg.Branch),
	}, nil
}

func (d *Daemon) worktreeRemovedHere(ctx context.Context, msg protocol.WorktreeRemovedMessage) (struct{}, error) {
	d.closeWorktreeSessions(d.originPlace(ctx), msg.Path)
	for _, seedID := range msg.Seeds {
		if _, err := d.appendSeedNote(seedID, protocol.Deref(msg.Note), who.Attn(), "", nil, false, ""); err != nil {
			d.logf("worktree removal: noting %s on seed %s: %v", msg.Path, seedID, err)
		}
	}
	return struct{}{}, nil
}

func (d *Daemon) worktreeDeletionHappened(ctx context.Context, mainRepo, path string) bool {
	if _, err := os.Stat(path); os.IsNotExist(err) {
		return true
	}
	states, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(runCtx context.Context, client *git.Client) ([]git.WorktreeState, error) {
		return client.ListWorktreeStates(runCtx, mainRepo)
	})
	if err != nil {
		return false
	}
	for _, state := range states {
		if state.Path == path {
			return false
		}
	}
	return true
}

func (d *Daemon) settleProviderRemovedWorktree(ctx context.Context, mainRepo, branch string, keepBranch bool) error {
	deleteBranch := d.worktreeBranchIsDeletable(branch, keepBranch)
	return d.gitExecution().Run(ctx, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(runCtx context.Context, client *git.Client) error {
		if err := client.PruneWorktrees(runCtx, mainRepo); err != nil {
			return fmt.Errorf("provider removed a worktree of %s but pruning its registration failed: %w", mainRepo, err)
		}
		if deleteBranch {
			d.deleteDeletableWorktreeBranch(runCtx, client, mainRepo, branch)
		}
		return nil
	})
}

func (d *Daemon) deleteWorktreeBranch(ctx context.Context, client *git.Client, mainRepo, branch string, keepBranch bool) {
	if d.worktreeBranchIsDeletable(branch, keepBranch) {
		d.deleteDeletableWorktreeBranch(ctx, client, mainRepo, branch)
	}
}

func (d *Daemon) worktreeBranchIsDeletable(branch string, keepBranch bool) bool {
	if branch == "" {
		return false
	}
	if keepBranch {
		d.logf("Preserved branch %s because an open seed can continue from it", branch)
		return false
	}
	return true
}

func (d *Daemon) deleteDeletableWorktreeBranch(ctx context.Context, client *git.Client, mainRepo, branch string) {
	if err := client.DeleteBranch(ctx, mainRepo, branch, true); err != nil {
		d.logf("Warning: worktree deleted but failed to delete branch %s: %v", branch, err)
		return
	}
	d.logf("Deleted branch %s along with worktree", branch)
}

func (d *Daemon) finalizeDeletedWorktree(protection worktreeCleanupProtection, wt *store.Worktree, seeds []string, opts deleteWorktreeOptions) *removalFailure {
	_, err := Call[struct{}](protection.Context(), d.router(), protocol.WorktreeRemovedMessage{
		Cmd: protocol.CmdWorktreeRemoved, Path: wt.Path, Seeds: seeds, Note: protocol.Ptr(worktreeRemovalNote(wt, opts)),
	})
	d.store.RemoveWorktree(wt.Path)
	d.publishFact(FactWorktreeDeleted, wt.Path, nil)
	if err != nil {
		return &removalFailure{err: fmt.Errorf("worktree %s was removed, but closing its sessions and noting its seeds failed: %w", wt.Path, err), unclassified: true}
	}
	return nil
}

func (d *Daemon) closeWorktreeSessions(target machine, path string) {
	wanted := target.normalize(path)
	for _, session := range d.store.List("") {
		if !d.sessionPlace(session.ID).SameAs(target) || !target.normalize(session.Directory).AtOrBelow(wanted) {
			continue
		}
		d.terminateSession(session.ID, syscall.SIGTERM)
		if err := d.closeSession(session.ID, store.SessionClose{By: who.User(), Reason: "worktree deleted"}); err != nil {
			d.logf("close deleted worktree session %s: %v", session.ID, err)
			continue
		}
	}
}

func (d *Daemon) classifyDeleteWorktreeGitError(path string, force bool, err error) error {
	kind := deleteWorktreeFailureGitError
	forceable := false
	if !force && d.worktreeHasLocalChanges(path) {
		kind = deleteWorktreeFailureDirtyWorktree
		forceable = true
	}
	return &deleteWorktreeError{
		err:       err,
		kind:      kind,
		forceable: forceable,
	}
}

func (d *Daemon) classifyDeleteWorktreeProviderError(path string, force bool, err error) error {
	kind := deleteWorktreeFailureProviderError
	forceable := false
	if !force && isDirtyWorktreeDeleteError(err) && d.worktreeHasLocalChanges(path) {
		kind = deleteWorktreeFailureDirtyWorktree
		forceable = true
	}
	return &deleteWorktreeError{
		err:       err,
		kind:      kind,
		forceable: forceable,
	}
}

func isDirtyWorktreeDeleteError(err error) bool {
	message := err.Error()
	return strings.Contains(message, "contains modified or untracked files") &&
		strings.Contains(message, "use --force to delete it")
}

func (d *Daemon) worktreeHasLocalChanges(path string) bool {
	dirtyFiles, err := gitValue(context.Background(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (int, error) {
		return client.WorktreeDirtyCount(ctx, path)
	})
	return err == nil && dirtyFiles > 0
}

type worktreeNotFoundError struct {
	path string
}

func (e *worktreeNotFoundError) Error() string {
	return "worktree not found in registry: " + e.path
}

func (d *Daemon) handleCreateWorktree(conn net.Conn, msg *protocol.CreateWorktreeMessage) {
	_, err := d.doCreateWorktree(msg)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	d.sendOK(conn)
}

func (d *Daemon) handleDeleteWorktree(conn net.Conn, msg *protocol.DeleteWorktreeMessage) {
	if result := d.deleteWorktree(msg); !result.Success {
		d.sendError(conn, protocol.Deref(result.Error))
		return
	}
	d.sendOK(conn)
}

func (d *Daemon) deleteWorktree(msg *protocol.DeleteWorktreeMessage) protocol.DeleteWorktreeResultMessage {
	result, err := Call[protocol.DeleteWorktreeResultMessage](context.Background(), d.router(), *msg)
	if err != nil {
		result = protocol.DeleteWorktreeResultMessage{Event: protocol.EventDeleteWorktreeResult, Path: msg.Path, Error: protocol.Ptr(err.Error())}
	}
	result.RequestID = msg.RequestID
	return result
}

func (d *Daemon) handleCreateWorktreeWS(client *wsClient, msg *protocol.CreateWorktreeMessage) {
	d.life.Go("handleCreateWorktreeWS", func() {
		path, err := d.doCreateWorktree(msg)
		result := protocol.CreateWorktreeResultMessage{
			Event:     protocol.EventCreateWorktreeResult,
			RequestID: msg.RequestID,
			Path:      protocol.Ptr(path),
			Success:   err == nil,
		}
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
			d.logf("Create worktree failed for %s: %v", msg.Branch, err)
		} else {
			d.logf("Create worktree succeeded: %s at %s", msg.Branch, path)
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleDeleteWorktreeWS(client *wsClient, msg *protocol.DeleteWorktreeMessage) {
	d.life.Go("handleDeleteWorktreeWS", func() {
		defer d.publishFact(FactWorktreeSessionsRemoved, msg.Path, nil)

		result := d.deleteWorktree(msg)
		if result.Success {
			d.logf("Delete worktree succeeded: %s", msg.Path)
		} else {
			d.logf("Delete worktree failed for %s: %s", msg.Path, protocol.Deref(result.Error))
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) deleteWorktreeHere(_ context.Context, msg protocol.DeleteWorktreeMessage) (protocol.DeleteWorktreeResultMessage, error) {
	result := protocol.DeleteWorktreeResultMessage{Event: protocol.EventDeleteWorktreeResult, Path: msg.Path, Success: true}
	err := d.doDeleteWorktree(msg.Path, deleteWorktreeOptions{Force: protocol.Deref(msg.Force)})
	if err == nil {
		return result, nil
	}
	result.Success = false
	result.Error = protocol.Ptr(err.Error())
	var deleteErr *deleteWorktreeError
	if errors.As(err, &deleteErr) {
		if deleteErr.kind != "" {
			result.ReasonKind = string(deleteErr.kind)
		}
		result.Forceable = protocol.Ptr(deleteErr.forceable)
	}
	return result, nil
}
