package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// previewItems is how many files or commits a preview names before it counts the rest.
const previewItems = 200

type worktreeAccess struct {
	ctx     context.Context
	profile string
	d       *Daemon
	state   *worktreeAccessState
}

type worktreeAccessState struct {
	loaded bool
	uses   []workedDirectory
	err    error
}

type workedDirectory struct {
	profile   string
	directory normalizedPath
}

func (d *Daemon) worktreeAccessFor(ctx context.Context, profile string) worktreeAccess {
	return worktreeAccess{ctx: ctx, profile: profile, d: d, state: &worktreeAccessState{}}
}

func (a worktreeAccess) worked() ([]workedDirectory, error) {
	if a.state != nil && a.state.loaded {
		return a.state.uses, a.state.err
	}
	work, err := a.d.workOnThisMachine(a.ctx)
	if err != nil {
		a.d.logf("worktree access: reading which profiles worked where failed: %v", err)
		if a.state != nil {
			a.state.loaded = true
			a.state.err = err
		}
		return nil, err
	}
	resolved := make([]workedDirectory, 0, len(work.uses))
	for _, use := range work.uses {
		if directory := a.d.sessionDirectories.canonical(use.directory); !directory.Empty() {
			resolved = append(resolved, workedDirectory{profile: use.profile, directory: directory})
		}
	}
	if a.state != nil {
		a.state.loaded = true
		a.state.uses = resolved
	}
	return resolved, nil
}

func (a worktreeAccess) allows(host, path string) bool {
	if a.profile == "" || a.d == nil || !a.d.machineFor(host).IsLocal() {
		return false
	}
	uses, err := a.worked()
	if err != nil {
		return false
	}
	root := localMachine().normalize(path)
	worked := false
	for _, use := range uses {
		if !use.directory.AtOrBelow(root) {
			continue
		}
		if use.profile == a.profile {
			return true
		}
		worked = true
	}
	return !worked
}

func (a worktreeAccess) owns(row store.SavedCheckout) bool {
	if row.Owner == "" {
		return a.allows("", row.Path)
	}
	return row.Owner == a.profile
}

func (a worktreeAccess) allowsSweepPath(path string) bool {
	if a.profile == "" {
		return true
	}
	if !a.allows("", path) {
		return false
	}
	canon := localMachine().canonicalize(path).path
	if saved, err := a.d.store.SavedCheckoutsFor("", canon, ""); err == nil {
		for _, row := range saved {
			if row.Path == canon && row.Owner != "" && row.Owner != a.profile {
				return false
			}
		}
	}
	return true
}

func (a worktreeAccess) owner(path string) (string, error) {
	uses, err := a.worked()
	if err != nil {
		return "", err
	}
	root := localMachine().normalize(path)
	var workers []string
	for _, use := range uses {
		if use.directory.AtOrBelow(root) && !slices.Contains(workers, use.profile) {
			workers = append(workers, use.profile)
		}
	}
	switch {
	case len(workers) == 0 || slices.Contains(workers, a.profile):
		return a.profile, nil
	case len(workers) == 1:
		return workers[0], nil
	}
	return "", nil
}

type sessionDirectories struct {
	mu    sync.Mutex
	paths map[string]normalizedPath
}

func (s *sessionDirectories) canonical(raw string) normalizedPath {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return normalizedPath{on: localMachine()}
	}
	s.mu.Lock()
	if path, ok := s.paths[trimmed]; ok {
		s.mu.Unlock()
		return path
	}
	s.mu.Unlock()
	if resolved, err := localMachine().resolveSymlinks(git.ExpandPath(trimmed)); err == nil {
		path := normalizedPath{on: localMachine(), path: filepath.Clean(resolved)}
		s.mu.Lock()
		if s.paths == nil {
			s.paths = map[string]normalizedPath{}
		}
		s.paths[trimmed] = path
		s.mu.Unlock()
		return path
	}
	return localMachine().normalize(trimmed)
}

func (d *Daemon) socketWorktreeProfile(caller protocol.SessionID, callerProfile, requested string) (string, error) {
	requested = strings.TrimSpace(requested)
	if callerProfile == "" && caller != "" {
		callerProfile, _ = d.store.SessionProfileID(caller)
	}
	if callerProfile != "" {
		if requested != "" {
			if chosen, err := d.resolveGardenProfile("", requested, ""); err != nil {
				return "", err
			} else if chosen.ID != callerProfile {
				return "", protocol.Refuse(protocol.RefusalInvalidInput, "your session belongs to another profile than %s", requested)
			}
		}
		return callerProfile, nil
	}
	if d.enrollmentStatus().IsOutpost() && requested == "" {
		return "", nil
	}
	profile, err := d.resolveGardenProfile("", requested, "")
	return profile.ID, err
}

func (d *Daemon) savedWorktrees(mainRepo string, access worktreeAccess) []protocol.SavedWorktree {
	var rows []store.SavedCheckout
	var err error
	if access.profile == "" && d.enrollmentStatus().IsOutpost() {
		rows, err = d.store.SavedCheckouts(mainRepo)
	} else {
		rows, err = d.profileStore(access.profile).SavedCheckouts(mainRepo)
	}
	if err != nil {
		d.logf("worktree list: reading saved checkouts failed: %v", err)
		return nil
	}
	out := make([]protocol.SavedWorktree, 0, len(rows))
	for _, row := range rows {
		owned := access.owns(row)
		if access.profile != "" && !owned {
			continue
		}
		saved := protocol.SavedWorktree{
			Path: row.Path, Generation: row.Generation, MainRepo: row.MainRepo, Branch: row.Branch,
			Phase: protocol.SavedWorktreePhase(row.Phase), SavedAt: row.CreatedAt.UTC().Format(time.RFC3339),
		}
		if owned {
			saved.Recovery = d.savedWorktreeRecovery(row)
		}
		out = append(out, saved)
	}
	return out
}

func (d *Daemon) savedWorktreeRecovery(row store.SavedCheckout) *protocol.WorktreeRecovery {
	recovery := &protocol.WorktreeRecovery{Actions: []protocol.WorktreeRecoveryAction{}}
	if row.Failure != "" {
		recovery.Failure = protocol.Ptr(row.Failure)
	}
	switch {
	case d.checkoutCoord.holdsLeftover(row.Generation):
		recovery.Problem = protocol.Ptr("attn is still settling what the last daemon left of it")
	case row.Phase == store.SavedCheckoutSaving:
		recovery.Actions = append(recovery.Actions, protocol.WorktreeRecoveryActionFinishRemoval)
		recovery.Problem = protocol.Ptr("removing it stopped partway; delete it again to finish")
	case row.Phase == store.SavedCheckoutRestoring && d.checkoutCoord.coveringRestore(row.Path) != nil:
	case row.Phase == store.SavedCheckoutRestoring:
		recovery.Actions = append(recovery.Actions, protocol.WorktreeRecoveryActionRestore, protocol.WorktreeRecoveryActionDiscard)
		recovery.Problem = protocol.Ptr(fmt.Sprintf("putting it back stopped partway: free %s and branch %s, then restore it, or discard the save to keep what is there", row.Path, row.Branch))
	default:
		recovery.Actions = append(recovery.Actions, protocol.WorktreeRecoveryActionRestore, protocol.WorktreeRecoveryActionDiscard)
		if occupant := d.registeredCheckoutOf(row); occupant != "" {
			recovery.OccupiedBy = protocol.Ptr(occupant)
			recovery.Problem = protocol.Ptr(fmt.Sprintf("branch %s is checked out at %s", row.Branch, occupant))
		}
	}
	return recovery
}

func (d *Daemon) registeredCheckoutOf(row store.SavedCheckout) string {
	for _, wt := range d.store.ListWorktreesByRepo(row.MainRepo) {
		if wt.Branch == row.Branch && wt.Path != row.Path && !wt.Prunable {
			return wt.Path
		}
	}
	return ""
}

func (d *Daemon) checkoutOfBranch(ctx context.Context, row store.SavedCheckout) (string, error) {
	return gitValue(ctx, d.gitExecution(), reopenGitTask, func(ctx context.Context, client *git.Client) (string, error) {
		live, err := client.ObserveLiveWorktrees(ctx, row.MainRepo)
		if err != nil {
			return "", err
		}
		for _, entry := range live {
			if entry.Branch == row.Branch && entry.Path != row.Path {
				return entry.Path, nil
			}
		}
		return "", nil
	})
}

type worktreeRestoreRefusal string

const (
	restoreOccupied     worktreeRestoreRefusal = "occupied"
	restoreConflict     worktreeRestoreRefusal = "conflict"
	restorePending      worktreeRestoreRefusal = "pending"
	restoreNotFound     worktreeRestoreRefusal = "not_found"
	restoreUnauthorized worktreeRestoreRefusal = "unauthorized"
	restoreFailed       worktreeRestoreRefusal = "failed"
)

func (d *Daemon) restoreWorktree(ctx context.Context, access worktreeAccess, path, generation string) protocol.WorktreeRestoreResult {
	path = localMachine().canonicalize(path).path
	result := protocol.WorktreeRestoreResult{Path: path}
	refuse := func(kind worktreeRestoreRefusal, format string, args ...any) protocol.WorktreeRestoreResult {
		result.Error = protocol.Ptr(fmt.Sprintf(format, args...))
		result.ReasonKind = string(kind)
		return result
	}
	_ = d.worktreeMaintenance.ProtectFromAutomaticCleanup(ctx, func(protection foregroundCleanupProtection) error {
		lease, err := d.checkoutCoord.acquireExclusive(protection.Context(), d.checkoutKeyForPath(path), checkoutLeaseRestoring)
		if err != nil {
			result = refuse(restoreFailed, "%v", err)
			return nil
		}
		defer lease.release()
		for {
			rows, err := d.savedCheckoutsAt("", path)
			switch {
			case err != nil:
				result = refuse(restoreFailed, "reading the saved worktrees at %s failed: %v", path, err)
				return nil
			case len(rows) == 0:
				result = refuse(restoreNotFound, "attn holds no saved worktree at %s", path)
				return nil
			}
			row := rows[len(rows)-1]
			if generation != "" {
				chosen, found := savedGeneration(rows, generation)
				if !found {
					result = refuse(restoreNotFound, "attn holds no saved worktree %s at %s", generation, path)
					return nil
				}
				row = chosen
			} else if branches := savedBranches(rows); branches > 1 {
				result = refuse(restoreConflict, "%d saved worktrees of different branches name %s; choose one with --generation, or reopen the session of the one you want", branches, path)
				return nil
			}
			if waited, err := lease.expand(protection.Context(), checkoutKey{path: path, mainRepo: row.MainRepo, branch: row.Branch}); err != nil {
				result = refuse(restoreFailed, "%v", err)
				return nil
			} else if waited {
				continue
			}
			if !access.owns(row) {
				result = refuse(restoreUnauthorized, "only the profile that %s was saved for can restore it", path)
				return nil
			}
			pending, conflict, err := d.prepareRestorePathClaimed(path)
			switch {
			case err != nil:
				result = refuse(restoreFailed, "%v", err)
				return nil
			case pending != "":
				result = refuse(restorePending, "%s", pending)
				return nil
			case conflict != "":
				result = refuse(restoreConflict, "%s", conflict)
				return nil
			}
			back, err := d.savedReturnOfClaimed(row, generation != "")
			switch {
			case err != nil:
				result = refuse(restoreFailed, "reading the saved worktrees at %s failed: %v", path, err)
				return nil
			case back.pending != "":
				result = refuse(restorePending, "%s", back.pending)
				return nil
			case back.refuse != "":
				result = refuse(restoreConflict, "%s", back.refuse)
				return nil
			case back.row == nil:
				result = refuse(restoreNotFound, "attn holds no saved worktree at %s", path)
				return nil
			}
			occupant, err := d.checkoutOfBranch(protection.Context(), *back.row)
			if err != nil {
				result = refuse(restoreFailed, "reading where branch %s is checked out failed: %v", back.row.Branch, err)
				return nil
			}
			if occupant != "" {
				result.OccupiedBy = protocol.Ptr(occupant)
				result = refuse(restoreOccupied, "branch %s is checked out at %s; open that checkout, or free the branch there and restore again; the saved work stays at %s", back.row.Branch, occupant, back.row.Ref)
				return nil
			}
			moved, err := d.checkSavedTip(protection.Context(), *back.row)
			switch {
			case err != nil:
				result = refuse(restoreFailed, "inspecting branch %s failed: %v", back.row.Branch, err)
				return nil
			case moved != "":
				result = refuse(restoreConflict, "%s", moved)
				return nil
			}
			if !checkout.Local(path).Missing() {
				result = refuse(restoreFailed, "%s is taken, so the saved worktree stays saved", path)
				return nil
			}
			if err := d.restoreSavedCheckout(protection, *back.row, lease); err != nil {
				result = refuse(restoreFailed, "%v", err)
				return nil
			}
			result.Success = true
			return nil
		}
	})
	return result
}

func savedGeneration(rows []store.SavedCheckout, generation string) (store.SavedCheckout, bool) {
	i := slices.IndexFunc(rows, func(row store.SavedCheckout) bool { return row.Generation == generation })
	if i < 0 {
		return store.SavedCheckout{}, false
	}
	return rows[i], true
}

func savedBranches(rows []store.SavedCheckout) int {
	branches := map[string]bool{}
	for _, row := range rows {
		branches[row.Branch] = true
	}
	return len(branches)
}

func unsavedPreview(work git.ChangedWork) *protocol.WorktreeUnsavedPreview {
	preview := &protocol.WorktreeUnsavedPreview{Token: work.Token, Bytes: int(work.Bytes()), Files: []protocol.WorktreeUnsavedFile{}}
	for i, file := range work.Files {
		if i == previewItems {
			preview.Omitted = len(work.Files) - i
			break
		}
		preview.Files = append(preview.Files, protocol.WorktreeUnsavedFile{Path: file.Path, Status: file.Status, Bytes: int(file.Bytes)})
	}
	return preview
}

func (d *Daemon) handleWorktreeRestore(ctx context.Context, conn net.Conn, msg *protocol.WorktreeRestoreMessage, caller protocol.SessionID, callerProfile string) {
	profile, err := d.socketWorktreeProfile(caller, callerProfile, protocol.Deref(msg.Profile))
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	ctx, cancel := d.connectionContext(ctx, conn)
	defer cancel()
	result := d.restoreWorktree(ctx, d.worktreeAccessFor(ctx, profile), msg.Path, protocol.Deref(msg.Generation))
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: result.Success, Error: result.Error, WorktreeRestoreResult: &result})
}

func (d *Daemon) handleWorktreeRestoreWS(client *wsClient, msg *protocol.WorktreeRestoreMessage) {
	d.life.Go("handleWorktreeRestoreWS", func() {
		ctx := d.life.Context()
		result := d.restoreWorktree(ctx, d.worktreeAccessFor(ctx, client.selectedProfile()), msg.Path, protocol.Deref(msg.Generation))
		d.sendToClient(client, protocol.WorktreeRestoreResultEvent{
			Event: protocol.EventWorktreeRestoreResult, RequestID: msg.RequestID, WorktreeRestoreResult: result,
		})
	})
}

func (d *Daemon) handleWorktreeRemovalPreviewWS(client *wsClient, msg *protocol.WorktreeRemovalPreviewMessage) {
	d.life.Go("handleWorktreeRemovalPreviewWS", func() {
		ctx, cancel := context.WithCancel(d.life.Context())
		defer cancel()
		d.life.Go("handleWorktreeRemovalPreviewWS.gone", func() {
			select {
			case <-client.gone:
				cancel()
			case <-ctx.Done():
			}
		})
		event := protocol.WorktreeRemovalPreviewResultEvent{Event: protocol.EventWorktreeRemovalPreviewResult, RequestID: msg.RequestID, Success: true}
		preview, err := d.previewWorktreeRemovals(ctx, time.Now(), d.worktreeAccessFor(ctx, client.selectedProfile()), func(progress protocol.WorktreeRemovalPreviewProgress) {
			d.sendToClient(client, protocol.WorktreeRemovalPreviewProgressEvent{Event: protocol.EventWorktreeRemovalPreviewProgress, RequestID: msg.RequestID, Progress: progress})
		})
		if err != nil {
			event.Success, event.Error = false, protocol.Ptr(err.Error())
		} else {
			event.WorktreeRemovalPreview = &preview
		}
		d.sendToClient(client, event)
	})
}

type worktreeDiscardRefusal string

const (
	discardNeedsConsent worktreeDiscardRefusal = "needs_consent"
	discardPending      worktreeDiscardRefusal = "pending"
	discardNotFound     worktreeDiscardRefusal = "not_found"
	discardUnauthorized worktreeDiscardRefusal = "unauthorized"
	discardConflict     worktreeDiscardRefusal = "conflict"
	discardFailed       worktreeDiscardRefusal = "failed"
)

func (d *Daemon) discardSavedWorktree(ctx context.Context, access worktreeAccess, path, generation, confirm string) protocol.WorktreeDiscardResult {
	path = localMachine().canonicalize(path).path
	result := protocol.WorktreeDiscardResult{Path: path}
	refuse := func(kind worktreeDiscardRefusal, format string, args ...any) protocol.WorktreeDiscardResult {
		result.Error = protocol.Ptr(fmt.Sprintf(format, args...))
		result.ReasonKind = string(kind)
		return result
	}
	_ = d.worktreeMaintenance.ProtectFromAutomaticCleanup(ctx, func(protection foregroundCleanupProtection) error {
		lease, err := d.checkoutCoord.acquireExclusive(protection.Context(), d.checkoutKeyForPath(path), checkoutLeaseDiscarding)
		if err != nil {
			result = refuse(discardFailed, "%v", err)
			return nil
		}
		defer lease.release()
		for {
			rows, err := d.savedCheckoutsAt("", path)
			switch {
			case err != nil:
				result = refuse(discardFailed, "reading the saved worktrees at %s failed: %v", path, err)
				return nil
			case len(rows) == 0:
				result = refuse(discardNotFound, "attn holds no saved worktree at %s", path)
				return nil
			case generation == "" && len(rows) > 1:
				result = refuse(discardConflict, "%d saved worktrees name %s; choose one with --generation, or reopen the session of the one to keep first", len(rows), path)
				return nil
			}
			row := rows[0]
			if generation != "" {
				chosen, found := savedGeneration(rows, generation)
				if !found {
					result = refuse(discardNotFound, "attn holds no saved worktree %s at %s", generation, path)
					return nil
				}
				row = chosen
			}
			if waited, err := lease.expand(protection.Context(), checkoutKey{path: path, mainRepo: row.MainRepo, branch: row.Branch}); err != nil {
				result = refuse(discardFailed, "%v", err)
				return nil
			} else if waited {
				continue
			}
			switch {
			case !access.owns(row):
				result = refuse(discardUnauthorized, "only the profile that %s was saved for can discard what attn saved of it", path)
				return nil
			case d.checkoutCoord.holdsLeftover(row.Generation):
				result = refuse(discardPending, "attn is still settling what the last daemon left of %s; try again shortly", path)
				return nil
			case row.Phase == store.SavedCheckoutSaving:
				result = refuse(discardConflict, "removing %s stopped partway; delete it again to finish, then discard it", path)
				return nil
			}
			loss, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.SavedLoss, error) {
				return client.SavedCheckoutLoss(ctx, row.MainRepo, gitSavedCheckout(row))
			})
			if err != nil {
				result = refuse(discardFailed, "reading what attn saved of %s failed: %v", path, err)
				return nil
			}
			if confirm != loss.Token {
				result.Loss = lossPreview(loss)
				if confirm == "" {
					result = refuse(discardNeedsConsent, "discarding %s loses what only its save holds; approve that loss to discard it", path)
					return nil
				}
				result = refuse(discardNeedsConsent, "what discarding %s loses is not what you approved; review it again", path)
				return nil
			}
			if loss.Held {
				err = d.runCheckoutMutation(context.WithoutCancel(protection.Context()), lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
					return client.ReleaseSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row))
				})
				if err != nil {
					result = refuse(discardFailed, "releasing %s failed: %v", row.Ref, err)
					return nil
				}
			}
			if err := d.store.ForgetSavedCheckout(row.Generation); err != nil {
				result = refuse(discardFailed, "forgetting the saved worktree at %s failed: %v", path, err)
				return nil
			}
			result.Success = true
			return nil
		}
	})
	return result
}

func lossPreview(loss git.SavedLoss) *protocol.WorktreeSavedLoss {
	preview := &protocol.WorktreeSavedLoss{Token: loss.Token, Bytes: int(loss.Bytes()), Commits: []protocol.WorktreeLostCommit{}, Files: []protocol.WorktreeUnsavedFile{}}
	for i, commit := range loss.Commits {
		if i == previewItems {
			preview.CommitsOmitted = len(loss.Commits) - i
			break
		}
		preview.Commits = append(preview.Commits, protocol.WorktreeLostCommit{Commit: commit.Commit, Subject: commit.Subject})
	}
	for i, file := range loss.Files {
		if i == previewItems {
			preview.FilesOmitted = len(loss.Files) - i
			break
		}
		preview.Files = append(preview.Files, protocol.WorktreeUnsavedFile{Path: file.Path, Status: file.Status, Bytes: int(file.Bytes)})
	}
	return preview
}

func (d *Daemon) handleWorktreeDiscard(ctx context.Context, conn net.Conn, msg *protocol.WorktreeDiscardMessage, caller protocol.SessionID, callerProfile string) {
	profile, err := d.socketWorktreeProfile(caller, callerProfile, protocol.Deref(msg.Profile))
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	ctx, cancel := d.connectionContext(ctx, conn)
	defer cancel()
	result := d.discardSavedWorktree(ctx, d.worktreeAccessFor(ctx, profile), msg.Path, protocol.Deref(msg.Generation), protocol.Deref(msg.Confirm))
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: result.Success, Error: result.Error, WorktreeDiscardResult: &result})
}

func (d *Daemon) handleWorktreeDiscardWS(client *wsClient, msg *protocol.WorktreeDiscardMessage) {
	d.life.Go("handleWorktreeDiscardWS", func() {
		ctx := d.life.Context()
		result := d.discardSavedWorktree(ctx, d.worktreeAccessFor(ctx, client.selectedProfile()), msg.Path, protocol.Deref(msg.Generation), protocol.Deref(msg.Confirm))
		d.sendToClient(client, protocol.WorktreeDiscardResultEvent{
			Event: protocol.EventWorktreeDiscardResult, RequestID: msg.RequestID, WorktreeDiscardResult: result,
		})
	})
}
