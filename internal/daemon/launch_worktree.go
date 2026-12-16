package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// launchWorktree is a worktree launch's progress, stored with the launch so a retry or a resume
// goes on from where the last run stopped: what the repository and worktree steps found, and the
// hook handlers and providers fixed when the launch started.
type launchWorktree struct {
	MainRepo     string `json:"main_repo,omitempty"`
	StartingFrom string `json:"starting_from,omitempty"`
	Planned      string `json:"planned,omitempty"`
	Path         string `json:"path,omitempty"`
	Branch       string `json:"branch,omitempty"`
	// BranchMadeAt is the commit the branch started at when this launch made the branch; empty
	// when the branch was there before.
	BranchMadeAt  string `json:"branch_made_at,omitempty"`
	BranchExisted bool   `json:"branch_existed,omitempty"`
	// Shared is set when the existing branch asked for already had a worktree: the launch starts
	// in it, and neither makes a worktree nor runs the worktree hooks.
	Shared bool `json:"shared,omitempty"`
	// PutBack is set when the worktree came back from the checkout attn saved there, already set
	// up, so the worktree.after_create hooks do not run on it.
	PutBack      bool     `json:"put_back,omitempty"`
	BeforeCreate []string `json:"before_create,omitempty"`
	Providers    []string `json:"providers,omitempty"`
	AfterCreate  []string `json:"after_create,omitempty"`
}

const crashLaunchWorktreeMade = "launch-worktree-made-crash"

// newLaunchWorktree fixes the hooks a new worktree launch runs. On an outpost its plugins run its
// hooks inside the worktree step, because the home cannot list them before it reaches the outpost.
func (d *Daemon) newLaunchWorktree(req *spawnRequest) *launchWorktree {
	if req.msg.Worktree == nil {
		return nil
	}
	progress := &launchWorktree{}
	if protocol.Deref(req.msg.Host) == "" {
		registry := d.ensurePluginRegistry()
		progress.BeforeCreate = handlerPlugins(registry.handlersForSurface(worktreeBeforeCreateSurface))
		progress.Providers = handlerPlugins(registry.handlersForSurface(worktreeCreateProviderSurface))
		progress.AfterCreate = handlerPlugins(registry.handlersForSurface(worktreeAfterCreateSurface))
	}
	return progress
}

func handlerPlugins(handlers []pluginSurfaceHandler) []string {
	plugins := make([]string, len(handlers))
	for i, handler := range handlers {
		plugins[i] = handler.PluginName
	}
	return plugins
}

// launchWorktreeSteps reads the repository and makes the worktree. A start that names a repository
// reads it in its repository step, once that step has found or cloned it.
func (d *Daemon) launchWorktreeSteps(req *spawnRequest) []launchStep {
	if req.msg.Worktree == nil {
		return nil
	}
	var steps []launchStep
	if host := protocol.Deref(req.msg.Host); host != "" {
		on := " on " + d.outpostName(host)
		if req.repository == nil {
			steps = append(steps, launchStep{LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindRepository, Label: "Read " + filepath.Base(req.cwd) + on}, run: func(ctx context.Context) error { return d.readWorktreeRepository(ctx, req) }})
		}
		return append(steps, launchStep{LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindWorktree, Label: worktreeStepLabel(req.msg.Worktree) + on}, run: func(ctx context.Context) error { return d.makeRemoteLaunchWorktree(ctx, req) }})
	}
	if req.repository == nil {
		steps = append(steps, launchStep{LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindRepository, Label: repositoryStepLabel(req)}, run: func(ctx context.Context) error { return d.readWorktreeRepository(ctx, req) }})
	}
	for _, plugin := range req.worktree.BeforeCreate {
		steps = append(steps, d.worktreeHookStep(req, plugin, worktreeBeforeCreateSurface, "Run "+plugin+" before creating the worktree", func() any {
			return req.worktreeRequest().beforeCreate()
		}))
	}
	steps = append(steps, launchStep{LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindWorktree, Label: worktreeStepLabel(req.msg.Worktree)}, run: func(ctx context.Context) error { return d.makeLaunchWorktree(ctx, req) }})
	for _, plugin := range req.worktree.AfterCreate {
		steps = append(steps, d.worktreeHookStep(req, plugin, worktreeAfterCreateSurface, "Run "+plugin+" after creating the worktree", func() any {
			return worktreeAfterCreateHookParams{MainRepo: req.worktree.MainRepo, Path: req.worktree.Path, Branch: req.worktree.Branch}
		}))
	}
	return steps
}

func (d *Daemon) worktreeHookStep(req *spawnRequest, plugin, surface, label string, params func() any) launchStep {
	return launchStep{
		LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindWorktreeHook, Label: label},
		run: func(ctx context.Context) error {
			if req.worktree.Shared || (req.worktree.PutBack && surface == worktreeAfterCreateSurface) {
				return nil
			}
			return d.runWorktreeHook(ctx, plugin, surface, params())
		},
	}
}

func repositoryStepLabel(req *spawnRequest) string {
	name := filepath.Base(req.cwd)
	if protocol.Deref(req.msg.Worktree.CloneURL) == "" {
		return "Read " + name
	}
	if _, err := os.Stat(filepath.Join(req.cwd, ".git")); err != nil {
		return "Clone " + name
	}
	return "Fetch " + name
}

func worktreeStepLabel(worktree *protocol.LaunchWorktree) string {
	if protocol.Deref(worktree.Existing) {
		return "Check out " + worktree.Branch
	}
	label := "Create worktree " + worktree.Branch
	if from := protocol.Deref(worktree.StartingFrom); from != "" {
		label += " from " + from
	}
	return label
}

func (req *spawnRequest) worktreeRequest() worktreeRequest {
	return worktreeRequest{
		mainRepo: req.worktree.MainRepo, branch: req.msg.Worktree.Branch, startingFrom: req.worktree.StartingFrom, existing: protocol.Deref(req.msg.Worktree.Existing),
		fetch: req.repository != nil, recovering: req.policy.resumesLaunch,
	}
}

func (req *spawnRequest) worktreeOwner() *protocol.DelegationWorktreeOwner {
	return &protocol.DelegationWorktreeOwner{Token: string(req.msg.ID), Recovering: req.policy.resumesLaunch}
}

// readWorktreeRepository reads the repository a new worktree is made from, on the launch's machine.
func (d *Daemon) readWorktreeRepository(ctx context.Context, req *spawnRequest) error {
	if protocol.Deref(req.msg.Host) != "" {
		return d.readRemoteLaunchRepository(ctx, req)
	}
	return d.readLaunchRepository(ctx, req)
}

func (d *Daemon) readLaunchRepository(ctx context.Context, req *spawnRequest) error {
	asked := req.msg.Worktree
	if cloneURL := protocol.Deref(asked.CloneURL); cloneURL != "" {
		if err := d.gitExecution().Run(ctx, gitTask{Kind: gitTaskBranch, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			if _, err := client.EnsureRepo(ctx, cloneURL, req.cwd); err != nil {
				return err
			}
			if err := client.FetchRemotes(ctx, req.cwd); err != nil {
				return fmt.Errorf("repo exists but fetch failed: %w", err)
			}
			return nil
		}); err != nil {
			return err
		}
	}
	mainRepo, err := d.resolveWorktreeRepository(ctx, req.cwd)
	if err != nil {
		return err
	}
	startingFrom := protocol.Deref(asked.StartingFrom)
	if startingFrom == "" && !protocol.Deref(asked.Existing) {
		startingFrom, err = gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskRepositoryInfo, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (string, error) {
			current, err := client.GetCurrentBranch(ctx, mainRepo)
			if err != nil {
				return "", err
			}
			return defaultStartingPoint(ctx, client, mainRepo, current)
		})
		if err != nil {
			return err
		}
	}
	req.worktree.MainRepo, req.worktree.StartingFrom = mainRepo, startingFrom
	if protocol.Deref(asked.Existing) {
		if err := d.findBranchWorktree(ctx, req); err != nil {
			return err
		}
	}
	return d.recordLaunchProgress(req)
}

// findBranchWorktree marks the launch shared when the existing branch it checks out already has a
// worktree, as a second open of the same pull request finds the first one's.
func (d *Daemon) findBranchWorktree(ctx context.Context, req *spawnRequest) error {
	branch := req.worktreeRequest().localBranch()
	entries, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) ([]git.WorktreeEntry, error) {
		return client.ObserveLiveWorktrees(ctx, req.worktree.MainRepo)
	})
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if strings.TrimSpace(entry.Branch) == branch {
			req.worktree.Path, req.worktree.Branch, req.worktree.Shared = entry.Path, branch, true
			return nil
		}
	}
	return nil
}

func (d *Daemon) readRemoteLaunchRepository(ctx context.Context, req *spawnRequest) error {
	info, err := Call[protocol.GetRepoInfoResultMessage](ctx, d.router(), protocol.GetRepoInfoMessage{Cmd: protocol.CmdGetRepoInfo, Host: req.msg.Host, Repo: req.cwd})
	if err == nil && (!info.Success || info.Info == nil) {
		err = errors.New(protocol.Deref(info.Error))
	}
	if err != nil {
		return fmt.Errorf("read the repository at %s: %w", req.cwd, err)
	}
	startingFrom := protocol.Deref(req.msg.Worktree.StartingFrom)
	if startingFrom == "" && !protocol.Deref(req.msg.Worktree.Existing) {
		startingFrom = info.Info.DefaultBranch
	}
	req.worktree.MainRepo, req.worktree.StartingFrom = info.Info.Repo, startingFrom
	if protocol.Deref(req.msg.Worktree.Existing) {
		branch := req.worktreeRequest().localBranch()
		if strings.TrimSpace(info.Info.CurrentBranch) == branch {
			req.worktree.Path, req.worktree.Branch, req.worktree.Shared = info.Info.Repo, branch, true
		} else {
			for _, wt := range info.Info.Worktrees {
				if strings.TrimSpace(wt.Branch) == branch {
					req.worktree.Path, req.worktree.Branch, req.worktree.Shared = wt.Path, branch, true
					break
				}
			}
		}
	}
	return d.recordLaunchProgress(req)
}

// makeLaunchWorktree makes the launch's worktree, owned by its session, or adopts the one an
// interrupted earlier run made.
func (d *Daemon) makeLaunchWorktree(ctx context.Context, req *spawnRequest) error {
	if req.worktree.Shared {
		return d.launchInWorktree(req, req.worktree.Path, req.worktree.Branch)
	}
	r, owner := req.worktreeRequest(), req.worktreeOwner()
	made := req.worktree.Path
	if made == "" {
		made = r.path()
	}
	path, err := d.adoptOwnedWorktree(ctx, r.mainRepo, r.localBranch(), made, owner)
	if errors.Is(err, errWorktreeUnclaimed) && made == req.worktree.Planned {
		path, err = d.finishPlannedWorktree(ctx, req, r)
	}
	if err != nil {
		return err
	}
	if path == "" {
		for _, provider := range req.worktree.Providers {
			if _, err := d.awaitSurfaceHandler(ctx, provider, worktreeCreateProviderSurface); err != nil {
				return err
			}
		}
		req.worktree.Planned = r.path()
		req.worktree.Branch = r.localBranch()
		req.worktree.BranchExisted = d.branchCommit(ctx, r.mainRepo, r.localBranch()) != ""
		if err := d.recordLaunchProgress(req); err != nil {
			return err
		}
		var made madeWorktree
		made, err = d.makeWorktree(ctx, req.protection, r)
		path, req.worktree.PutBack = made.path, made.putBack
		if err != nil {
			if _, statErr := os.Stat(req.worktree.Planned); os.IsNotExist(statErr) {
				req.worktree.Planned, req.worktree.Branch, req.worktree.BranchExisted = "", "", false
				_ = d.recordLaunchProgress(req)
			}
			return err
		}
		if !req.worktree.BranchExisted {
			req.worktree.BranchMadeAt = d.branchCommit(ctx, r.mainRepo, r.localBranch())
		}
		if !req.worktree.BranchExisted || req.worktree.PutBack {
			if err := d.recordLaunchProgress(req); err != nil {
				return err
			}
		}
		crashpoint.At(crashLaunchWorktreeMade)
	}
	branch, err := d.claimWorktree(ctx, path, r.localBranch(), "", owner)
	if err != nil {
		return err
	}
	return d.launchInWorktree(req, path, branch)
}

// finishPlannedWorktree takes the worktree an earlier run of this launch began at its planned path
// and was cut short before claiming. No session has run in it, so its checkout is written afresh.
// Any worktree.create provider of the launch may have made it, so each counts as having set it up.
func (d *Daemon) finishPlannedWorktree(ctx context.Context, req *spawnRequest, r worktreeRequest) (string, error) {
	path, branch := req.worktree.Planned, r.localBranch()
	if wt := d.readWorktreeFromGit(ctx, path); wt == nil || strings.TrimSpace(wt.Branch) != branch {
		return "", fmt.Errorf("the checkout of %s at %s was cut short before git registered it; remove %s and retry", branch, path, path)
	}
	if err := d.gitExecution().Run(ctx, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.FinishWorktreeCheckout(ctx, path)
	}); err != nil {
		return "", err
	}
	if !req.worktree.BranchExisted && req.worktree.BranchMadeAt == "" {
		req.worktree.BranchMadeAt = d.branchCommit(ctx, r.mainRepo, branch)
	}
	setup := store.WorktreeSetup{Known: true, Plugins: slices.Clone(req.worktree.Providers)}
	for _, hook := range req.worktree.AfterCreate {
		if !slices.Contains(setup.Plugins, hook) {
			setup.Plugins = append(setup.Plugins, hook)
		}
	}
	d.registerCreatedWorktree(req.protection, r.mainRepo, path, branch, setup)
	return path, nil
}

func (d *Daemon) makeRemoteLaunchWorktree(ctx context.Context, req *spawnRequest) error {
	if req.worktree.Shared {
		return d.launchInWorktree(req, req.worktree.Path, req.worktree.Branch)
	}
	asked, owner := req.msg.Worktree, req.worktreeOwner()
	var result protocol.WorktreeCreation
	var err error
	if protocol.Deref(asked.Existing) {
		result, err = Call[protocol.WorktreeCreation](ctx, d.router(), protocol.CreateWorktreeFromBranchMessage{
			Cmd: protocol.CmdCreateWorktreeFromBranch, Host: req.msg.Host, Owner: owner, MainRepo: req.worktree.MainRepo, Branch: asked.Branch,
			Fetch: protocol.Ptr(req.repository != nil),
		})
	} else {
		result, err = Call[protocol.WorktreeCreation](ctx, d.router(), protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, Host: req.msg.Host, Owner: owner, MainRepo: req.worktree.MainRepo, Branch: asked.Branch, StartingFrom: protocol.Ptr(req.worktree.StartingFrom),
		})
	}
	if err == nil && result.Path != "" && result.Branch != "" {
		if recordErr := d.launchInWorktree(req, result.Path, result.Branch); recordErr != nil && result.Error == nil {
			return recordErr
		}
	}
	if err == nil && result.Error != nil {
		err = errors.New(*result.Error)
	}
	return err
}

// launchInWorktree moves the launching session into its new worktree, named for it unless the
// spawn named the session.
func (d *Daemon) launchInWorktree(req *spawnRequest, path, branch string) error {
	req.worktree.Path, req.worktree.Branch = path, branch
	req.cwd = path
	if req.launch.recorded {
		if err := d.store.AddCheckedUnlessTeardown(d.spawnSessionRecord(req), req.chosenLabel()); err != nil {
			return fmt.Errorf("move session %s into its worktree: %w", req.msg.ID, err)
		}
	}
	return d.recordLaunchProgress(req)
}

// branchCommit answers the commit `branch` points at in `repo`, or nothing when it has none.
func (d *Daemon) branchCommit(ctx context.Context, repo, branch string) string {
	commit, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (string, error) {
		return client.ResolveCommit(ctx, repo, "refs/heads/"+branch)
	})
	if err != nil {
		return ""
	}
	return commit
}

// removeDroppedLaunchWorktree removes the worktree a launch made when the launch is dropped before
// its terminal started, with everything in it, as the failed tile says before Close, so a later
// start of the same branch makes it afresh. A worktree the launch adopted instead
// of making, one this session does not own, and one another session is in stay. The branch goes
// with the worktree only when the launch made the branch and nothing has moved it since. A
// worktree on an outpost stays.
func (d *Daemon) removeDroppedLaunchWorktree(id protocol.SessionID, worktree *launchWorktree, host string) {
	if worktree == nil || worktree.Shared {
		return
	}
	path := worktree.Path
	unclaimedPlanned := false
	if path == "" {
		if worktree.Planned == "" {
			return
		}
		path = worktree.Planned
		unclaimedPlanned = true
	}
	if host != "" {
		d.logf("launch %s: kept the worktree %s on %s that the dropped launch made", id, path, host)
		return
	}
	if unclaimedPlanned {
		if _, err := os.Stat(path); os.IsNotExist(err) {
			return
		}
	}
	if err := d.verifyDelegationWorktreeOwner(path, string(id)); err != nil {
		if !unclaimedPlanned || !errors.Is(err, os.ErrNotExist) || !d.isPlannedLaunchWorktree(worktree, path) {
			d.logf("launch %s: kept the worktree %s: %v", id, path, err)
			return
		}
	}
	if d.anotherSessionIn(path, id) {
		d.logf("launch %s: kept the worktree %s, where another session runs", id, path)
		return
	}
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(d.life.Context(), func(protection foregroundCleanupProtection) error {
		path = localMachine().canonicalize(path).path
		release, err := d.worktreeClaims.claim(protection.Context(), path, worktreeClaimRemoving)
		if err != nil {
			return err
		}
		defer release()
		wt := &store.Worktree{Path: path, MainRepo: worktree.MainRepo, Branch: worktree.Branch}
		branchMade := worktree.BranchMadeAt != "" && d.branchCommit(protection.Context(), worktree.MainRepo, worktree.Branch) == worktree.BranchMadeAt
		if !branchMade && worktree.Branch != "" {
			d.logf("launch %s: kept the branch %s, which the launch did not make or which moved since", id, worktree.Branch)
		}
		opts := deleteWorktreeOptions{RemovalAction: "removed", RemovalReason: "its launch was dropped before its session started"}
		if failure := d.disposeUnstartedLaunch(protection, wt, branchMade, opts); failure != nil {
			return failure.err
		}
		d.recordWorktreeRemoval(wt, opts, time.Now())
		return nil
	})
	if err != nil {
		d.logf("launch %s: remove the worktree %s it made: %v", id, path, err)
	}
}

func (d *Daemon) isPlannedLaunchWorktree(worktree *launchWorktree, path string) bool {
	wt := d.readWorktreeFromGit(d.life.Context(), path)
	if wt == nil || worktree.MainRepo == "" || worktree.Branch == "" {
		return false
	}
	return localMachine().canonicalize(wt.MainRepo).path == localMachine().canonicalize(worktree.MainRepo).path &&
		strings.TrimSpace(wt.Branch) == worktree.Branch
}

func (d *Daemon) anotherSessionIn(path string, id protocol.SessionID) bool {
	here := localMachine()
	wanted := here.normalize(path)
	for _, session := range d.store.List("") {
		if session.ID != id && d.sessionPlace(session.ID).SameAs(here) && here.normalize(session.Directory).AtOrBelow(wanted) {
			return true
		}
	}
	return false
}

func (d *Daemon) recordLaunchProgress(req *spawnRequest) error {
	if !req.launch.recorded {
		return nil
	}
	request, err := d.marshalLaunchRequest(req, launchPolicyOf(req.policy))
	if err != nil {
		return err
	}
	return d.store.SetLaunchRequest(req.msg.ID, request)
}
