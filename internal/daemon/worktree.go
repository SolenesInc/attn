package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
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

type worktreeRequest struct {
	mainRepo      string
	branch        string
	startingFrom  string
	existing      bool
	fetch         bool
	requestedPath string
	recovering    bool
}

func (r worktreeRequest) localBranch() string {
	if r.existing {
		return strings.TrimPrefix(r.branch, "origin/")
	}
	return r.branch
}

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

type madeWorktree struct {
	path, branch string
	putBack      bool
}

func (d *Daemon) checkoutKeyForPath(path string) checkoutKey {
	key := checkoutKey{path: path}
	if wt := d.store.GetWorktree(path); wt != nil {
		key.mainRepo, key.branch = wt.MainRepo, wt.Branch
		return key
	}
	if rows, err := d.store.SavedCheckoutsFor("", path, ""); err == nil && len(rows) > 0 {
		for _, row := range rows {
			if row.Path == path {
				key.mainRepo, key.branch = row.MainRepo, row.Branch
				break
			}
		}
	}
	return key
}

func (d *Daemon) makeWorktreeClaimed(ctx context.Context, protection foregroundCleanupProtection, r worktreeRequest, lease *checkoutLease) (madeWorktree, error) {
	if path, branch, held, err := d.putBackSavedWorktreeClaimed(ctx, protection, r, lease); held || err != nil {
		return madeWorktree{path: path, branch: branch, putBack: true}, err
	}
	path, branch, provider, err := d.dispatchWorktreeCreateProvider(ctx, r.mainRepo, r.localBranch(), r.from(), r.requestedPath, r.recovering)
	if err != nil {
		return madeWorktree{}, err
	}
	if provider == "" {
		path, branch = r.path(), r.localBranch()
		err = d.gitExecution().Run(ctx, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			if r.existing {
				return d.checkOutWorktree(ctx, client, r, path)
			}
			d.fetchStartingPoint(ctx, client, r.mainRepo, r.startingFrom)
			return client.CreateWorktreeFromPoint(ctx, r.mainRepo, r.branch, path, r.startingFrom)
		})
		if err != nil {
			return madeWorktree{}, err
		}
	} else {
		path = localMachine().canonicalize(path).path
		if _, expandErr := lease.expand(ctx, checkoutKey{path: path, mainRepo: r.mainRepo, branch: branch}); expandErr != nil {
			return madeWorktree{}, expandErr
		}
	}
	d.registerCreatedWorktree(protection, r.mainRepo, path, branch, d.setupOfNewWorktree(provider))
	return madeWorktree{path: path, branch: branch}, nil
}

func (d *Daemon) putBackSavedWorktreeClaimed(ctx context.Context, protection foregroundCleanupProtection, r worktreeRequest, lease *checkoutLease) (string, string, bool, error) {
	targetPath := r.path()
	rows, err := d.store.SavedCheckoutsFor(r.mainRepo, targetPath, r.localBranch())
	if err != nil {
		return "", "", true, err
	}
	if len(rows) == 0 {
		return "", "", false, nil
	}
	back, err := d.savedReturnForClaimed(r.mainRepo, targetPath, r.localBranch())
	switch {
	case err != nil:
		return "", "", true, err
	case back.refuse != "" || back.pending != "":
		return "", "", true, fmt.Errorf("attn holds saved work there: %s", cmp.Or(back.refuse, back.pending))
	case back.row == nil:
		if err := d.requireFinishedCheckoutClaimed(targetPath); err != nil {
			return "", "", true, err
		}
		if r.existing && checkout.Local(targetPath).Present() {
			if wt := d.readWorktreeFromGit(ctx, targetPath); wt != nil && strings.TrimSpace(wt.Branch) == r.localBranch() {
				return targetPath, r.localBranch(), true, nil
			}
		}
		return "", "", false, nil
	case !r.existing:
		return "", "", true, fmt.Errorf("attn holds saved work of %s on branch %s; a new branch cannot start over it", back.row.Path, back.row.Branch)
	}
	if moved, err := d.checkSavedTip(ctx, *back.row); err != nil || moved != "" {
		return "", "", true, cmp.Or(err, errors.New(moved))
	}
	if !checkout.Local(back.row.Path).Missing() {
		return "", "", true, fmt.Errorf("%s is taken, so the saved worktree stays saved", back.row.Path)
	}
	lease.setKind(checkoutLeaseRestoring)
	if err := d.restoreSavedCheckout(protection, *back.row); err != nil {
		return "", "", true, err
	}
	return back.row.Path, back.row.Branch, true, nil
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

func (d *Daemon) checkOutWorktree(ctx context.Context, client *git.Client, r worktreeRequest, path string) error {
	if err := client.PruneWorktrees(ctx, r.mainRepo); err != nil {
		return err
	}
	if strings.HasPrefix(r.branch, "origin/") {
		if r.fetch {
			d.fetchStartingPoint(ctx, client, r.mainRepo, r.branch)
		}
		_, err := client.CreateWorktreeFromRemoteBranch(ctx, r.mainRepo, r.branch, path)
		return err
	}
	return client.CreateWorktreeFromBranch(ctx, r.mainRepo, r.branch, path)
}

func (d *Daemon) registerCreatedWorktree(_ foregroundCleanupProtection, mainRepo, path, branch string, setup store.WorktreeSetup) {
	wt := &store.Worktree{
		Path:      path,
		Branch:    branch,
		MainRepo:  mainRepo,
		CreatedAt: time.Now(),
		Setup:     setup,
	}
	fact := busFactJSON(FactWorktreeCreated, wt.Path, protocol.Worktree{
		Path:      wt.Path,
		Branch:    wt.Branch,
		MainRepo:  wt.MainRepo,
		CreatedAt: protocol.Ptr(wt.CreatedAt.Format(time.RFC3339)),
	})
	if d.store.AddWorktree(wt, fact) {
		d.announceCommitted()
	}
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
	RemovalAction  string
	RemovalReason  string
	SaveChanges    string
	SaveUnfinished bool
	Requester      string
	CloseSessions  bool
}

type deleteWorktreeFailureKind string

const (
	deleteWorktreeFailureDirtyWorktree deleteWorktreeFailureKind = "dirty_worktree"
	deleteWorktreeFailureKept          deleteWorktreeFailureKind = "kept"
	deleteWorktreeFailureProviderError deleteWorktreeFailureKind = "provider_error"
	deleteWorktreeFailureNotFound      deleteWorktreeFailureKind = "not_found"
	deleteWorktreeFailureGitError      deleteWorktreeFailureKind = "git_error"
	deleteWorktreeFailureInUse         deleteWorktreeFailureKind = "in_use"
)

type deleteWorktreeError struct {
	err  error
	kind deleteWorktreeFailureKind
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
	finishOperation := d.beginGitOperationFor(protocol.GitOperationKindDeleteWorktree, path, d.worktreeOwnerProfiles(path, opts.Requester)...)
	defer func() {
		finishOperation(err)
	}()
	lease, err := d.checkoutCoord.acquireExclusive(protection.Context(), d.checkoutKeyForPath(path), checkoutLeaseRemoving)
	if err != nil {
		return &deleteWorktreeError{err: err, kind: deleteWorktreeFailureGitError}
	}
	defer lease.release()

	var wt *store.Worktree
	for {
		wt = d.store.GetWorktree(path)
		if wt == nil {
			wt = d.readWorktreeFromGit(protection.Context(), path)
		}
		if wt == nil {
			wt, err = d.worktreeOfInterruptedRemoval(path)
			if err != nil {
				return &deleteWorktreeError{err: err, kind: deleteWorktreeFailureGitError}
			}
		}
		if wt != nil {
			waited, expandErr := lease.expand(protection.Context(), checkoutKey{path: path, mainRepo: wt.MainRepo, branch: wt.Branch})
			if expandErr != nil {
				return &deleteWorktreeError{err: expandErr, kind: deleteWorktreeFailureGitError}
			}
			if waited {
				continue
			}
		}
		break
	}
	if d.enrollmentStatus().IsHome() {
		own, others := d.sessionsWorkingIn("", path, opts.Requester)
		if others || len(own) > 0 && !opts.CloseSessions {
			kind, why := worktreeInUse(opts.Requester, own, others)
			return &deleteWorktreeError{err: fmt.Errorf("kept %s: %s", path, why), kind: kind}
		}
	}
	if wt == nil {
		if _, statErr := os.Stat(path); os.IsNotExist(statErr) {
			d.logf("Worktree %s doesn't exist and not in registry, treating as already deleted", path)
			d.publishFact(FactWorktreeDeleted, path, nil)
			lease.release()
			if _, err := Call[struct{}](protection.Context(), d.router(), protocol.WorktreeRemovedMessage{Cmd: protocol.CmdWorktreeRemoved, Path: path}); err != nil {
				return &deleteWorktreeError{err: fmt.Errorf("worktree %s is gone, but closing its sessions failed: %w", path, err), kind: deleteWorktreeFailureGitError}
			}
			return nil
		}
		return &deleteWorktreeError{err: &worktreeNotFoundError{path: path}, kind: deleteWorktreeFailureNotFound}
	}

	if failure := d.saveAndRemoveCheckout(protection, wt, opts, lease); failure != nil {
		return classifyDeleteWorktreeFailure(failure)
	}
	d.recordWorktreeRemoval(wt, opts, time.Now())
	return nil
}

type removalFailure struct {
	err          error
	fromProvider bool
	unclassified bool
}

func (d *Daemon) worktreeOfInterruptedRemoval(path string) (*store.Worktree, error) {
	rows, err := d.store.SavedCheckoutsFor("", path, "")
	if err != nil {
		return nil, err
	}
	for _, row := range rows {
		if row.Path == path && row.Phase == store.SavedCheckoutSaving && row.Commit != "" {
			return &store.Worktree{Path: row.Path, MainRepo: row.MainRepo, Branch: row.Branch}, nil
		}
	}
	return nil, nil
}

func (d *Daemon) disposeUnstartedLaunch(protection worktreeCleanupProtection, wt *store.Worktree, branchMade bool, opts deleteWorktreeOptions, lease *checkoutLease) *removalFailure {
	rows, err := d.savedCheckoutsAt(wt.MainRepo, wt.Path)
	if err != nil {
		return &removalFailure{err: fmt.Errorf("kept %s: reading its saved generations failed: %w", wt.Path, err), unclassified: true}
	}
	if len(rows) > 0 {
		return keptCheckout(wt.Path, "it holds work attn saved before, so it is not the launch's to throw away")
	}
	plan, err := Call[protocol.WorktreeRemovalPlan](protection.Context(), d.router(), protocol.WorktreeRemovalPrepareMessage{
		Cmd: protocol.CmdWorktreeRemovalPrepare, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch,
	})
	if err != nil {
		return &removalFailure{err: fmt.Errorf("worktree %s was left in place: %w", wt.Path, err), unclassified: true}
	}
	deleteBranch := branchMade && d.worktreeBranchIsDeletable(wt.Branch, plan.KeepBranch)
	handled, providerErr := d.dispatchWorktreeDeleteProvider(wt.MainRepo, wt.Path, wt.Branch, true)
	if !handled && providerErr == nil {
		deleteErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			if err := client.DeleteWorktree(ctx, wt.MainRepo, wt.Path, true); err != nil {
				return err
			}
			if deleteBranch {
				d.deleteDeletableWorktreeBranch(ctx, client, wt.MainRepo, wt.Branch)
			}
			return nil
		})
		if deleteErr != nil {
			return &removalFailure{err: deleteErr}
		}
		return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, opts, lease)
	}
	if !d.worktreeDeletionHappened(protection.Context(), wt.MainRepo, wt.Path) {
		if providerErr == nil {
			providerErr = errors.New("worktree delete provider reported success but the worktree still exists")
		}
		return &removalFailure{err: providerErr, fromProvider: true}
	}
	settleErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		if err := client.ForgetMissingWorktree(ctx, wt.MainRepo, wt.Path); err != nil {
			return fmt.Errorf("provider removed %s but clearing its registration failed: %w", wt.Path, err)
		}
		if deleteBranch {
			d.deleteDeletableWorktreeBranch(ctx, client, wt.MainRepo, wt.Branch)
		}
		return nil
	})
	if settleErr != nil {
		return &removalFailure{err: settleErr}
	}
	return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, opts, lease)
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

func (d *Daemon) finalizeDeletedWorktree(protection worktreeCleanupProtection, wt *store.Worktree, seeds []string, opts deleteWorktreeOptions, lease *checkoutLease) *removalFailure {
	fact := busFact(FactWorktreeDeleted, wt.Path)
	if d.store.RemoveWorktree(wt.Path, fact) {
		d.announceCommitted()
	}
	d.queueNativeBuildCachePrune()
	lease.release()
	_, err := Call[struct{}](protection.Context(), d.router(), protocol.WorktreeRemovedMessage{
		Cmd: protocol.CmdWorktreeRemoved, Path: wt.Path, Seeds: seeds, Note: protocol.Ptr(worktreeRemovalNote(wt, opts)),
	})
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

func classifyDeleteWorktreeFailure(failure *removalFailure) error {
	var kept *keptCheckoutError
	switch {
	case errors.As(failure.err, &kept):
		return &deleteWorktreeError{err: failure.err, kind: kept.kind}
	case failure.fromProvider:
		return &deleteWorktreeError{err: failure.err, kind: deleteWorktreeFailureProviderError}
	}
	return &deleteWorktreeError{err: failure.err, kind: deleteWorktreeFailureGitError}
}

type worktreeNotFoundError struct {
	path string
}

func (e *worktreeNotFoundError) Error() string {
	return "worktree not found in registry: " + e.path
}

func (d *Daemon) handleCreateWorktree(conn net.Conn, msg *protocol.CreateWorktreeMessage, callerProfile string) {
	path, err := d.doCreateWorktree(msg)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	d.recordLocalWorktreeCreator(protocol.Deref(msg.Host), msg.MainRepo, path, callerProfile)
	d.sendOK(conn)
}

func (d *Daemon) handleDeleteWorktree(conn net.Conn, msg *protocol.DeleteWorktreeMessage, caller protocol.SessionID, callerProfile string) {
	profile, err := d.socketWorktreeProfile(caller, callerProfile, protocol.Deref(msg.Profile))
	if err != nil && (msg.SaveChanges != nil || protocol.Deref(msg.Profile) != "") {
		d.sendError(conn, err.Error())
		return
	}
	result := d.deleteWorktree(msg, d.worktreeAccessFor(d.life.Context(), profile))
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: result.Success, Error: result.Error, DeleteWorktreeResult: &result})
}

func (d *Daemon) deleteWorktree(msg *protocol.DeleteWorktreeMessage, access worktreeAccess) protocol.DeleteWorktreeResultMessage {
	host := protocol.Deref(msg.Host)
	local := d.machineFor(host).IsLocal()
	allowed := access.allows(host, msg.Path)
	own, others := d.sessionsWorkingIn(host, msg.Path, access.profile)
	if others || len(own) > 0 && !protocol.Deref(msg.CloseSessions) {
		kind, why := worktreeInUse(access.profile, own, others)
		return protocol.DeleteWorktreeResultMessage{
			Event: protocol.EventDeleteWorktreeResult, Path: msg.Path, RequestID: msg.RequestID, ReasonKind: string(kind),
			Error: protocol.Ptr(fmt.Sprintf("kept %s: %s", msg.Path, why)),
		}
	}
	if access.profile != "" && local && !allowed {
		return protocol.DeleteWorktreeResultMessage{
			Event: protocol.EventDeleteWorktreeResult, Path: msg.Path, RequestID: msg.RequestID, ReasonKind: string(deleteWorktreeFailureKept),
			Error: protocol.Ptr(fmt.Sprintf("kept %s: %s", msg.Path, hiddenUnsavedReason(access, host))),
		}
	}
	if msg.SaveChanges != nil && !allowed {
		return protocol.DeleteWorktreeResultMessage{
			Event: protocol.EventDeleteWorktreeResult, Path: msg.Path, RequestID: msg.RequestID, ReasonKind: string(deleteWorktreeFailureKept),
			Error: protocol.Ptr(fmt.Sprintf("kept %s: %s", msg.Path, hiddenUnsavedReason(access, host))),
		}
	}
	routed := *msg
	routed.Profile = protocol.Ptr(access.profile)
	result, err := Call[protocol.DeleteWorktreeResultMessage](context.Background(), d.router(), routed)
	if err != nil {
		result = protocol.DeleteWorktreeResultMessage{Event: protocol.EventDeleteWorktreeResult, Path: msg.Path, Error: protocol.Ptr(err.Error())}
	}
	if !allowed && result.Unsaved != nil {
		result.Unsaved = nil
		result.Error = protocol.Ptr(protocol.Deref(result.Error) + "; " + hiddenUnsavedReason(access, host))
	}
	result.RequestID = msg.RequestID
	return result
}

func worktreeInUse(profile string, own []string, others bool) (deleteWorktreeFailureKind, string) {
	switch {
	case !others:
		return deleteWorktreeFailureInUse, fmt.Sprintf("sessions work in it (%s); close them first, or delete it with its sessions closed", strings.Join(own, ", "))
	case profile == "":
		return deleteWorktreeFailureKept, "sessions work in it; name their profile with --profile to close them"
	case len(own) == 0:
		return deleteWorktreeFailureKept, "a session of another profile works in it"
	}
	return deleteWorktreeFailureKept, fmt.Sprintf("sessions work in it (%s), and so does a session of another profile", strings.Join(own, ", "))
}

func (d *Daemon) sessionsWorkingIn(host, path, profile string) (own []string, others bool) {
	m := d.machineFor(host)
	root := m.normalize(path)
	for _, session := range d.store.List("") {
		if d.machineFor(protocol.Deref(session.Host)).ID() != m.ID() {
			continue
		}
		directory := session.Directory
		if m.IsLocal() {
			directory = d.localDirectory(session)
		}
		dir := m.normalize(directory)
		switch {
		case dir.Empty() || !dir.AtOrBelow(root):
		case session.ProfileID != profile:
			others = true
		default:
			own = append(own, cmp.Or(session.Label, string(session.ID)))
		}
	}
	return own, others
}

func hiddenUnsavedReason(access worktreeAccess, host string) string {
	switch {
	case host != "" && !access.d.machineFor(host).IsLocal():
		return "attn saves unfinished changes only for a worktree on this machine"
	case access.profile == "":
		return "name the profile whose sessions worked in it with --profile to see and save them"
	default:
		return "only a profile whose sessions worked in it can see and save them"
	}
}

func (d *Daemon) handleCreateWorktreeWS(client *wsClient, msg *protocol.CreateWorktreeMessage) {
	profileID := client.selectedProfile()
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
			d.recordLocalWorktreeCreator(protocol.Deref(msg.Host), msg.MainRepo, path, profileID)
			d.logf("Create worktree succeeded: %s at %s", msg.Branch, path)
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleDeleteWorktreeWS(client *wsClient, msg *protocol.DeleteWorktreeMessage) {
	d.life.Go("handleDeleteWorktreeWS", func() {
		defer d.publishFact(FactWorktreeSessionsRemoved, msg.Path, nil)

		result := d.deleteWorktree(msg, d.worktreeAccessFor(d.life.Context(), client.selectedProfile()))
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
	opts := deleteWorktreeOptions{SaveChanges: protocol.Deref(msg.SaveChanges), Requester: protocol.Deref(msg.Profile), CloseSessions: protocol.Deref(msg.CloseSessions)}
	if opts.SaveChanges != "" {
		opts.RemovalAction, opts.RemovalReason = "deleted", "at your request, with its unfinished changes saved to local Git"
	}
	err := d.doDeleteWorktree(msg.Path, opts)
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
	}
	var kept *keptCheckoutError
	if errors.As(err, &kept) && kept.unsaved != nil {
		result.Unsaved = unsavedPreview(*kept.unsaved)
	}
	return result, nil
}
