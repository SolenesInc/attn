package daemon

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/garden"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const (
	worktreeSweepKind    = "worktree_sweep"
	worktreeSweepTimeout = 30 * time.Minute
)

const (
	gardenUnreadableReason = "the home's Garden could not be read, so nothing here is decided"
	openSeedReason         = "an open seed points at it"
	repositoryGoneReason   = "its repository folder is gone; attn tracks the repository again when you create a worktree there"
)

const defaultWorktreeSweepIdleDays = 14

const maxWorktreeCleanupIdleDays = 365

const defaultWorktreeSweepInterval = time.Hour

func (d *Daemon) worktreeSweepIdle() time.Duration {
	if v := strings.TrimSpace(os.Getenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS")); v != "" {
		if days, err := strconv.Atoi(v); err == nil && days >= 0 {
			return time.Duration(days) * 24 * time.Hour
		}
	}
	days := resolveBoundedIntSetting(d.setting(setting.WorktreeCleanupIdleDays), defaultWorktreeSweepIdleDays, 1, maxWorktreeCleanupIdleDays)
	return time.Duration(days) * 24 * time.Hour
}

func worktreeSweepInterval() time.Duration {
	if v := strings.TrimSpace(os.Getenv("ATTN_WORKTREE_SWEEP_INTERVAL")); v != "" {
		if dur, err := time.ParseDuration(v); err == nil && dur > 0 {
			return dur
		}
	}
	return defaultWorktreeSweepInterval
}

func (d *Daemon) worktreeSweepEnabled() bool {
	if d.store == nil {
		return false
	}
	return d.on(setting.WorktreeSweepEnabled)
}

func (d *Daemon) registerWorktreeSweepCron(runner *jobs.Runner) {
	if err := runner.RegisterCron(
		worktreeSweepKind,
		worktreeSweepInterval(),
		d.worktreeSweepHandler,
		jobs.HandlerConfig{Timeout: worktreeSweepTimeout},
	); err != nil {
		d.logf("worktree sweep: register tick: %v", err)
	}
}

func (d *Daemon) worktreeSweepHandler(ctx context.Context, _ *jobs.Job) (any, error) {
	refreshed, removed, kept, err := d.runWorktreeSweep(ctx, d.clock.Wall())
	d.queueNativeBuildCachePrune()
	if errors.Is(err, errAutomaticWorktreeCleanupPreempted) {
		err = nil
	}
	return map[string]any{"refreshed": refreshed, "removed": removed, "kept": kept}, err
}

type worktreeSweepCandidate struct {
	repo  string
	state attngit.WorktreeState
}

func (d *Daemon) runWorktreeSweep(ctx context.Context, now time.Time) (refreshed, removed, kept int, err error) {
	err = d.worktreeMaintenance.RunSweep(ctx, func(lease *worktreeSweepLease) error {
		if d.home.Held() {
			return errAutomaticWorktreeCleanupPreempted
		}
		refreshed, removed, kept, err = d.worktreeSweepPassWithLease(lease, now)
		return err
	})
	return refreshed, removed, kept, err
}

func (d *Daemon) worktreeSweepPassWithLease(lease *worktreeSweepLease, now time.Time) (refreshed, removed, kept int, err error) {
	if d.store == nil {
		return 0, 0, 0, nil
	}

	ctx := lease.Context()
	byPolicy := d.sweepsByPolicy()
	repos := d.store.MonitoredWorktreeRepositories()
	candidatesByRepo := make(map[string][]worktreeSweepCandidate)
	for _, repo := range repos {
		if cause := context.Cause(ctx); cause != nil {
			return refreshed, removed, kept, cause
		}
		if _, statErr := os.Stat(repo); errors.Is(statErr, fs.ErrNotExist) {
			d.forgetMissingRepository(repo, now)
			continue
		}
		states, listErr := d.reconcileWorktreeRegistryContext(ctx, repo, now)
		if listErr != nil {
			if context.Cause(ctx) != nil {
				return refreshed, removed, kept, context.Cause(ctx)
			}
			for _, wt := range d.store.ListWorktreesByRepo(repo) {
				d.recordSweepVerdict(wt, sweepVerdict{store.WorktreeSweepUnknown,
					"the repository could not be refreshed, so nothing here is decided", time.Time{}}, now)
				kept++
			}
			continue
		}
		refreshed++
		if byPolicy {
			continue
		}
		facts, factsErr := d.sweepContext(ctx, repo)
		if factsErr != nil {
			if context.Cause(ctx) != nil {
				return refreshed, removed, kept, context.Cause(ctx)
			}
			d.logf("worktree sweep: %s: %v", repo, factsErr)
			for _, wt := range d.store.ListWorktreesByRepo(repo) {
				d.recordSweepVerdict(wt, sweepVerdict{store.WorktreeSweepUnknown, gardenUnreadableReason, time.Time{}}, now)
				kept++
			}
			continue
		}
		for _, state := range states {
			if state.Path == repo {
				continue
			}
			wt := d.store.GetWorktree(state.Path)
			if wt == nil {
				continue
			}
			if verdict, cheap := cheapWorktreeSweepVerdict(wt, state, facts, now, d.worktreeSweepIdle()); cheap {
				d.recordSweepVerdict(wt, verdict, now)
				kept++
				continue
			}
			candidatesByRepo[repo] = append(candidatesByRepo[repo], worktreeSweepCandidate{repo: repo, state: state})
		}
	}

	if byPolicy {
		var policyKept int
		removed, policyKept, err = d.sweepByPolicy(lease, now)
		kept += policyKept
		if err != nil {
			return refreshed, removed, kept, err
		}
	}
	for _, repo := range repos {
		candidates := candidatesByRepo[repo]
		if len(candidates) == 0 {
			continue
		}
		facts, factsErr := d.repositoryFactsContext(ctx, repo, now)
		if factsErr != nil {
			if context.Cause(ctx) != nil {
				return refreshed, removed, kept, context.Cause(ctx)
			}
			for _, candidate := range candidates {
				reason := "last refresh failed: " + factsErr.Error()
				if errors.Is(factsErr, errWorktreeStashCounts) {
					reason = "the repository could not be refreshed, so nothing here is decided"
				}
				d.recordSweepRefreshFailure(candidate.state.Path, factsErr, reason, now)
				kept++
			}
			continue
		}
		for _, candidate := range candidates {
			if cause := context.Cause(ctx); cause != nil {
				return refreshed, removed, kept, cause
			}
			if wentWithItsParent := d.store.GetWorktree(candidate.state.Path) == nil; wentWithItsParent {
				continue
			}
			observation, observeErr := d.observeWorktreeContext(ctx, facts, candidate.state, now)
			if observeErr != nil {
				if context.Cause(ctx) != nil {
					return refreshed, removed, kept, context.Cause(ctx)
				}
				d.recordSweepRefreshFailure(candidate.state.Path, observeErr, "last refresh failed: "+observeErr.Error(), now)
				kept++
				continue
			}
			if cause := context.Cause(ctx); cause != nil {
				return refreshed, removed, kept, cause
			}
			d.store.RecordWorktreeObservation(candidate.state.Path, observation, now)
			wt := d.store.GetWorktree(candidate.state.Path)
			current, currentErr := d.sweepContext(ctx, repo)
			if currentErr != nil {
				if context.Cause(ctx) != nil {
					return refreshed, removed, kept, context.Cause(ctx)
				}
				d.logf("worktree sweep: %s: %v", repo, currentErr)
				d.recordSweepVerdict(wt, sweepVerdict{store.WorktreeSweepUnknown, gardenUnreadableReason, time.Time{}}, now)
				kept++
				continue
			}
			verdict := worktreeSweepVerdict(wt, current, now, d.worktreeSweepIdle())
			d.recordSweepVerdict(wt, verdict, now)
			if verdict.Status != store.WorktreeSweepRemoved {
				kept++
				continue
			}
			if !d.worktreeSweepEnabled() {
				d.recordSweepVerdict(wt, sweepVerdict{store.WorktreeSweepScheduled,
					"eligible now; the sweep is off (Settings › Files and locations › Worktree sweep)", time.Time{}}, now)
				kept++
				continue
			}
			removal := deleteWorktreeOptions{RemovalAction: "removed", RemovalReason: verdict.Reason}
			deleteErr := lease.TryAutomaticRemoval(func(protection automaticWorktreeCleanupProtection) error {
				checkoutLease, err := d.checkoutCoord.acquireExclusive(protection.Context(), checkoutKey{path: wt.Path, mainRepo: wt.MainRepo, branch: wt.Branch}, checkoutLeaseRemoving)
				if err != nil {
					return err
				}
				defer checkoutLease.release()
				if err := d.finalWorktreeSweepGitCheck(protection.Context(), candidate); err != nil {
					return err
				}
				if err := d.finalWorktreeSweepProtectionCheck(protection.Context(), candidate); err != nil {
					return err
				}
				if err := d.requireRestoredCheckout(wt); err != nil {
					return err
				}
				if failure := d.saveAndRemoveCheckout(protection, wt, removal, checkoutLease); failure != nil {
					return failure.err
				}
				return nil
			})
			if errors.Is(deleteErr, errAutomaticWorktreeCleanupPreempted) {
				return refreshed, removed, kept, deleteErr
			}
			var unremovable *keptCheckoutError
			if errors.As(deleteErr, &unremovable) {
				d.recordSweepVerdict(wt, sweepVerdict{unremovable.sweepStatus(), unremovable.why, time.Time{}}, now)
				kept++
				continue
			}
			if deleteErr != nil {
				d.recordSweptWorktreeFailure(wt, deleteErr, now)
				kept++
				continue
			}
			d.recordWorktreeRemoval(wt, removal, now)
			d.logf("worktree sweep: reclaimed %s (%s)", wt.Path, verdict.Reason)
			removed++
		}
	}
	if removed > 0 {
		d.logf("worktree sweep: reclaimed %d worktree(s), kept %d", removed, kept)
	}
	return refreshed, removed, kept, nil
}

func cheapWorktreeSweepVerdict(wt *store.Worktree, state attngit.WorktreeState, facts sweepContext, now time.Time, idleFor time.Duration) (sweepVerdict, bool) {
	if state.Prunable {
		return sweepVerdict{store.WorktreeSweepKeptStale, "git still lists it but the directory is gone; delete the row to drop the record", time.Time{}}, true
	}
	if state.Locked {
		return sweepVerdict{store.WorktreeSweepUnknown, "git reports the worktree locked, so this pass leaves it alone", time.Time{}}, true
	}
	if wt.Pinned() {
		return sweepVerdict{store.WorktreeSweepPinned, "kept forever by you", time.Time{}}, true
	}
	if sessions := facts.liveSessions[wt.Path]; len(sessions) > 0 {
		return sweepVerdict{store.WorktreeSweepKeptLiveSession, fmt.Sprintf("%s is running in it", strings.Join(sessions, ", ")), time.Time{}}, true
	}
	if facts.seedOwned[wt.Path] {
		return sweepVerdict{store.WorktreeSweepKeptOpenSeed, openSeedReason, time.Time{}}, true
	}
	floor := wt.CreatedAt
	if activity, parseErr := time.Parse(time.RFC3339, wt.LastActivityAt); parseErr == nil && activity.After(floor) {
		floor = activity
	}
	if !floor.IsZero() && now.Before(floor.Add(idleFor)) {
		return sweepVerdict{store.WorktreeSweepScheduled,
			fmt.Sprintf("too young for deep inspection; age floor is %d of %d days", int(now.Sub(floor).Hours()/24), int(idleFor.Hours()/24)), floor.Add(idleFor)}, true
	}
	return sweepVerdict{}, false
}

func (d *Daemon) finalWorktreeSweepGitCheck(ctx context.Context, candidate worktreeSweepCandidate) error {
	states, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(runCtx context.Context, client *attngit.Client) ([]attngit.WorktreeState, error) {
		return client.ListWorktreeStates(runCtx, candidate.repo)
	})
	if err != nil {
		return err
	}
	matched := false
	for _, state := range states {
		if state.Path != candidate.state.Path {
			continue
		}
		matched = state.Branch == candidate.state.Branch && state.HeadSHA == candidate.state.HeadSHA && state.Detached == candidate.state.Detached && !state.Locked && !state.Prunable
		break
	}
	if !matched {
		return errors.New("worktree identity changed before deletion")
	}
	return nil
}

func (d *Daemon) finalWorktreeSweepProtectionCheck(ctx context.Context, candidate worktreeSweepCandidate) error {
	seedOwned, err := d.seedOwnedWorktrees(ctx, candidate.repo)
	if err != nil {
		return err
	}
	wt := d.store.GetWorktree(candidate.state.Path)
	if wt == nil || wt.Pinned() || len(d.liveSessionsByWorktree(candidate.repo)[wt.Path]) > 0 || seedOwned[wt.Path] {
		return errors.New("worktree gained protection before deletion")
	}
	return nil
}

type sweepContext struct {
	liveSessions map[string][]string
	seedOwned    map[string]bool
	integration  string
}

func (d *Daemon) sweepContext(ctx context.Context, repo string) (sweepContext, error) {
	seedOwned, err := d.seedOwnedWorktrees(ctx, repo)
	if err != nil {
		return sweepContext{}, err
	}
	return sweepContext{
		liveSessions: d.liveSessionsByWorktree(repo),
		seedOwned:    seedOwned,
		integration:  d.storedIntegrationBranch(repo),
	}, nil
}

func (d *Daemon) storedIntegrationBranch(repo string) string {
	if record := d.store.RepoIntegrationBranch(repo); record != nil {
		return record.Branch
	}
	return ""
}

type sweepVerdict struct {
	Status store.WorktreeSweepStatus
	Reason string
	At     time.Time
}

func worktreeSweepVerdict(wt *store.Worktree, facts sweepContext, now time.Time, idleFor time.Duration) sweepVerdict {
	if wt.Prunable {
		return sweepVerdict{store.WorktreeSweepKeptStale,
			"git still lists it but the directory is gone; delete the row to drop the record", time.Time{}}
	}
	if wt.Pinned() {
		return sweepVerdict{store.WorktreeSweepPinned, "kept forever by you", time.Time{}}
	}
	if sessions := facts.liveSessions[wt.Path]; len(sessions) > 0 {
		return sweepVerdict{store.WorktreeSweepKeptLiveSession,
			fmt.Sprintf("%s is running in it", strings.Join(sessions, ", ")), time.Time{}}
	}
	if facts.seedOwned[wt.Path] {
		return sweepVerdict{store.WorktreeSweepKeptOpenSeed, openSeedReason, time.Time{}}
	}
	if wt.ObservedAt == "" {
		return sweepVerdict{store.WorktreeSweepUnknown, "not refreshed yet", time.Time{}}
	}
	if wt.RefreshError != "" {
		return sweepVerdict{store.WorktreeSweepUnknown,
			"last refresh failed: " + wt.RefreshError, time.Time{}}
	}
	if wt.Dirty {
		return sweepVerdict{store.WorktreeSweepKeptDirty,
			fmt.Sprintf("%d uncommitted or untracked file(s)", wt.DirtyFiles), time.Time{}}
	}
	if wt.Stashes > 0 {
		return sweepVerdict{store.WorktreeSweepKeptDirty,
			fmt.Sprintf("%d stash entr%s on %s", wt.Stashes, plural(wt.Stashes, "y", "ies"), wt.Branch), time.Time{}}
	}
	base := facts.integration
	if base == "" {
		base = "the integration branch"
	}
	if wt.Detached && wt.MergedSignal != store.MergedSignalAncestor {
		return sweepVerdict{store.WorktreeSweepKeptDetached,
			fmt.Sprintf("detached HEAD at %s is not on %s, so its commits are on no branch", shortSHA(wt.HeadSHA), base), time.Time{}}
	}
	if wt.MergedSignal == store.MergedSignalNone {
		return sweepVerdict{store.WorktreeSweepKeptUnmerged,
			fmt.Sprintf("no merged signal for %s against %s", wt.Branch, base), time.Time{}}
	}
	if wt.Unpushed > 0 {
		return sweepVerdict{store.WorktreeSweepKeptUnpushed,
			fmt.Sprintf("%d commit(s) on %s the merge does not account for", wt.Unpushed, wt.Branch), time.Time{}}
	}

	lastActivity, err := time.Parse(time.RFC3339, wt.LastActivityAt)
	if err != nil {
		return sweepVerdict{store.WorktreeSweepUnknown, "no activity date observed yet", time.Time{}}
	}
	if wt.CreatedAt.After(lastActivity) {
		lastActivity = wt.CreatedAt
	}
	eligibleAt := lastActivity.Add(idleFor)
	if now.Before(eligibleAt) {
		return sweepVerdict{store.WorktreeSweepScheduled,
			fmt.Sprintf("merged and clean; idle %d of %d days",
				int(now.Sub(lastActivity).Hours()/24), int(idleFor.Hours()/24)), eligibleAt}
	}
	return sweepVerdict{store.WorktreeSweepRemoved,
		fmt.Sprintf("merged (%s) and clean, idle %d days", wt.MergedSignal, int(now.Sub(lastActivity).Hours()/24)), now}
}

func shortSHA(sha string) string {
	if len(sha) > 8 {
		return sha[:8]
	}
	return sha
}

func (d *Daemon) recordSweepVerdict(wt *store.Worktree, verdict sweepVerdict, now time.Time) {
	if verdict.Status == store.WorktreeSweepRemoved {
		return
	}
	at := ""
	if !verdict.At.IsZero() {
		at = verdict.At.Format(time.RFC3339)
	}
	if wt.SweepStatus == verdict.Status && wt.SweepReason == verdict.Reason && wt.SweepAt == at {
		return
	}
	d.store.SetWorktreeSweep(wt.Path, verdict.Status, verdict.Reason, verdict.At)
	if fresh := d.store.GetWorktree(wt.Path); fresh != nil {
		d.publishWorktreeState(fresh)
	}
}

func (d *Daemon) recordSweepRefreshFailure(path string, err error, reason string, now time.Time) {
	d.store.RecordWorktreeRefreshError(path, err.Error())
	if wt := d.store.GetWorktree(path); wt != nil {
		d.recordSweepVerdict(wt, sweepVerdict{store.WorktreeSweepUnknown, reason, time.Time{}}, now)
	}
}

func (d *Daemon) recordSweptWorktreeFailure(wt *store.Worktree, err error, now time.Time) {
	d.logf("worktree sweep: removing %s: %v", wt.Path, err)
	entry := store.WorktreeSweepLogEntry{
		Path: wt.Path, MainRepo: wt.MainRepo, Branch: wt.Branch,
		Action: "failed", Reason: err.Error(),
	}
	entry.ID = d.store.AppendWorktreeSweepLog(entry, now)
	wire := protocolSweepEntry(entry)
	d.publishFact(FactWorktreeSwept, wt.Path, worktreeSweptPayload{
		Entry:    &wire,
		Profiles: d.worktreeOwnerProfiles(wt.Path),
	})
}

func (d *Daemon) forgetMissingRepository(repo string, now time.Time) {
	d.logf("worktree sweep: %s is gone; no longer tracking it", repo)
	rows := d.store.ListWorktreesByRepo(repo)
	repoOwners := d.repoOwnerProfiles(repo)
	wtOwners := make(map[string][]string, len(rows))
	for _, wt := range rows {
		wtOwners[wt.Path] = d.worktreeOwnerProfiles(wt.Path)
	}
	d.store.ForgetWorktreeRepository(repo)
	facts := make([]bus.Event, 0, 2*len(rows)+1)
	for _, wt := range rows {
		facts = append(facts, bus.Event{Name: FactWorktreeDeleted, Subject: wt.Path})
		entry := store.WorktreeSweepLogEntry{
			Path: wt.Path, MainRepo: repo, Branch: wt.Branch,
			Action: "forgotten", Reason: repositoryGoneReason,
		}
		entry.ID = d.store.AppendWorktreeSweepLog(entry, now)
		wire := protocolSweepEntry(entry)
		facts = append(facts, busEventJSON(FactWorktreeSwept, entry.Path, worktreeSweptPayload{
			Entry:    &wire,
			Profiles: wtOwners[wt.Path],
		}))
	}
	repoEntry := store.WorktreeSweepLogEntry{
		Path: repo, MainRepo: repo, Action: "forgotten", Reason: repositoryGoneReason,
	}
	repoEntry.ID = d.store.AppendWorktreeSweepLog(repoEntry, now)
	repoWire := protocolSweepEntry(repoEntry)
	facts = append(facts, busEventJSON(FactWorktreeSwept, repoEntry.Path, worktreeSweptPayload{
		Entry:    &repoWire,
		Profiles: repoOwners,
	}))
	d.publishFacts(facts)
}

func removalActionAndReason(opts deleteWorktreeOptions) (string, string) {
	if opts.RemovalAction == "" {
		return "deleted", "at your request"
	}
	return opts.RemovalAction, opts.RemovalReason
}

func worktreeRemovalNote(wt *store.Worktree, opts deleteWorktreeOptions) string {
	action, reason := removalActionAndReason(opts)
	return fmt.Sprintf("attn %s the worktree %s (branch %s of %s): %s.",
		action, wt.Path, wt.Branch, wt.MainRepo, reason)
}

func (d *Daemon) recordWorktreeRemoval(wt *store.Worktree, opts deleteWorktreeOptions, now time.Time) {
	action, reason := removalActionAndReason(opts)
	entry := store.WorktreeSweepLogEntry{
		Path: wt.Path, MainRepo: wt.MainRepo, Branch: wt.Branch,
		Action: action, Reason: reason,
	}
	entry.ID = d.store.AppendWorktreeSweepLog(entry, now)
	wire := protocolSweepEntry(entry)
	d.publishFact(FactWorktreeSwept, wt.Path, worktreeSweptPayload{
		Entry:    &wire,
		Profiles: d.worktreeOwnerProfiles(wt.Path, opts.Requester),
	})
}

type normalizedExecution struct {
	cwd            normalizedPath
	repositoryRoot normalizedPath
	branch         string
}

func (d *Daemon) seedsForWorktree(target machine, wt *store.Worktree) ([]string, error) {
	wtPath := target.normalize(wt.Path)
	mainRepo := target.normalize(wt.MainRepo)
	var seeds []string
	err := d.eachSeedExecutionOn(target, false, func(seed garden.Seed, dispatch normalizedExecution) {
		if normalizedWorktreeOwnsExecution(wtPath, mainRepo, wt.Branch, dispatch) {
			seeds = append(seeds, seed.ID)
		}
	})
	return seeds, err
}

func (d *Daemon) seedOwnedWorktrees(ctx context.Context, repo string) (map[string]bool, error) {
	owned := make(map[string]bool)
	rows := d.store.ListWorktreesByRepo(repo)
	if len(rows) == 0 {
		return owned, nil
	}
	checkouts := make([]protocol.WorktreeCheckout, 0, len(rows))
	for _, row := range rows {
		checkouts = append(checkouts, protocol.WorktreeCheckout{Path: row.Path, Branch: row.Branch})
	}
	owners, err := Call[protocol.WorktreeSeedOwners](ctx, d.router(), protocol.WorktreeSeedOwnersMessage{
		Cmd: protocol.CmdWorktreeSeedOwners, MainRepo: repo, Worktrees: checkouts,
	})
	if err != nil {
		return nil, fmt.Errorf("reading the home's Garden: %w", err)
	}
	for _, path := range owners.OwnedPaths {
		owned[path] = true
	}
	return owned, nil
}

func (d *Daemon) worktreeSeedOwnersHere(ctx context.Context, msg protocol.WorktreeSeedOwnersMessage) (protocol.WorktreeSeedOwners, error) {
	target := d.originPlace(ctx)
	mainRepo := target.normalize(msg.MainRepo)
	type normalizedCheckout struct {
		raw, branch string
		path        normalizedPath
	}
	checkouts := make([]normalizedCheckout, len(msg.Worktrees))
	for i, checkout := range msg.Worktrees {
		checkouts[i] = normalizedCheckout{
			raw:    checkout.Path,
			path:   target.normalize(checkout.Path),
			branch: checkout.Branch,
		}
	}
	owned := make(map[string]bool)
	err := d.eachSeedExecutionOn(target, true, func(_ garden.Seed, dispatch normalizedExecution) {
		for _, checkout := range checkouts {
			if !owned[checkout.raw] && normalizedWorktreeOwnsExecution(checkout.path, mainRepo, checkout.branch, dispatch) {
				owned[checkout.raw] = true
			}
		}
	})
	if err != nil {
		return protocol.WorktreeSeedOwners{}, err
	}
	owners := protocol.WorktreeSeedOwners{OwnedPaths: []string{}}
	for _, checkout := range msg.Worktrees {
		if owned[checkout.Path] {
			owners.OwnedPaths = append(owners.OwnedPaths, checkout.Path)
		}
	}
	return owners, nil
}

func normalizedWorktreeOwnsExecution(wtPath, mainRepo normalizedPath, branch string, dispatch normalizedExecution) bool {
	if dispatch.cwd.AtOrBelow(wtPath) {
		return true
	}
	return branch != "" && dispatch.branch == branch && dispatch.repositoryRoot.Equal(mainRepo)
}

func (d *Daemon) eachSeedExecutionOn(target machine, openOnly bool, visit func(garden.Seed, normalizedExecution)) error {
	return d.eachSeedExecution(target, openOnly, func(seed garden.Seed, place machine, dispatch garden.Execution) {
		visit(seed, normalizedExecution{
			cwd:            place.normalize(dispatch.Cwd),
			repositoryRoot: place.normalize(dispatch.RepositoryRoot),
			branch:         strings.TrimSpace(dispatch.Branch),
		})
	})
}

func (d *Daemon) eachSeedExecution(target machine, openOnly bool, visit func(garden.Seed, machine, garden.Execution)) error {
	all, err := d.rememberedGardenSeeds()
	if err != nil {
		return fmt.Errorf("reading seeds: %w", err)
	}
	dispatches, err := d.dispatchesCollection()
	if err != nil {
		return fmt.Errorf("reading seed executions: %w", err)
	}
	for _, seed := range all.seeds {
		if openOnly && garden.Closed(seed.Status) {
			continue
		}
		execID := protocol.TrimID(seed.LastExecutionID)
		if execID == "" {
			continue
		}
		execution, found, err := d.store.GetDocument(*dispatches, string(execID))
		if err != nil {
			return fmt.Errorf("reading seed executions: %w", err)
		}
		if !found {
			continue
		}
		dispatch, err := garden.DecodeExecution(execution.Body)
		if err != nil {
			d.logf("worktree sweep: seed %s has an unreadable execution: %v", seed.ID, err)
			continue
		}
		place := d.executionPlace(dispatch)
		if !place.CouldBe(target) {
			continue
		}
		visit(seed, place, dispatch)
	}
	return nil
}

func protocolSweepEntry(entry store.WorktreeSweepLogEntry) protocol.WorktreeSweepEntry {
	return protocol.WorktreeSweepEntry{
		ID: entry.ID, Path: entry.Path, MainRepo: entry.MainRepo,
		Branch: protocol.Ptr(entry.Branch), Action: entry.Action,
		Reason: protocol.Ptr(entry.Reason), At: entry.At,
	}
}
