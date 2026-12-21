package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

type reopenBranchKey struct {
	Repository string
	Branch     string
}

type reopenGit interface {
	BranchAvailability(ctx context.Context, repository, branch string) (branchInspection, error)
	BranchHoldsDirectory(ctx context.Context, repository, branch, subdir string) (bool, error)
}

func (d *Daemon) resolveReopen(
	ctx context.Context,
	entry protocol.SessionLedgerEntry,
) (sessionReopenVerdict, error) {
	verdict := sessionReopenVerdict{
		SessionID:      entry.ID,
		Entry:          &entry,
		Kind:           entry.Kind,
		DirectoryState: directoryUnknown,
		Execution:      d.reopenExecutionFromLedger(&entry),
		Resume:         strings.TrimSpace(d.store.GetResumeSessionID(entry.ID)),
		Live:           protocol.Deref(entry.ClosedAt) == "" && d.sessionActive(entry.ID),
	}
	d.planReopenProfile(&verdict)

	if protocol.Deref(entry.ClosedAt) == "" && d.isSessionLaunching(entry.ID) {
		verdict.Live = false
		verdict.Reason = fmt.Sprintf("session %s is launching; wait for it or retry its launch instead of reopening it", entry.ID)
		return verdict, nil
	}
	if verdict.Live {
		verdict.Reason = fmt.Sprintf("session %s is running; focus it instead of reopening it", entry.ID)
		return verdict, nil
	}
	if verdict.ProfileDeleted {
		verdict.Reason = fmt.Sprintf("profile %s was deleted; this session cannot reopen in another profile", verdict.ProfileID)
		return verdict, nil
	}
	_, hasLaunchIntent := d.store.LaunchIntent(entry.ID)
	inspection, err := Call[protocol.ReopenInspection](ctx, d.router(), protocol.ReopenInspectMessage{
		Cmd: protocol.CmdReopenInspect, Host: protocol.Deref(entry.Host), Target: verdict.machineTarget(),
		HasLaunchIntent: hasLaunchIntent, BranchMerged: d.branchMerged(entry.ID, verdict.Execution.Branch),
	})
	if err != nil {
		return sessionReopenVerdict{}, err
	}
	verdict.applyInspection(inspection)
	if host := protocol.Deref(entry.Host); host != "" && verdict.Reason != "" {
		verdict.Reason = fmt.Sprintf("on outpost %q: %s", d.outpostName(host), verdict.Reason)
	}

	return verdict, nil
}

type scheduledReopenGit struct {
	daemon *Daemon
}

var reopenGitTask = gitTask{Kind: gitTaskReopen, Lane: gitInteractive}

func (d *Daemon) scheduledReopenGit() scheduledReopenGit {
	return scheduledReopenGit{daemon: d}
}

func (g scheduledReopenGit) BranchAvailability(
	ctx context.Context,
	repository string,
	branch string,
) (branchInspection, error) {
	if _, err := os.Stat(repository); err != nil {
		if os.IsNotExist(err) {
			return branchInspection{State: branchStateGone, RepoMissing: true}, nil
		}
		return branchInspection{}, fmt.Errorf("inspect repository %s: %w", repository, err)
	}
	key := reopenBranchKey{
		Repository: localMachine().canonicalize(repository).path,
		Branch:     strings.TrimSpace(branch),
	}
	return g.daemon.reopenBranchSharedCalls().Do(ctx, key, func(sharedCtx context.Context) (branchInspection, error) {
		return gitValue(sharedCtx, g.daemon.gitExecution(), reopenGitTask, func(runCtx context.Context, client *attngit.Client) (branchInspection, error) {
			return inspectReopenBranchAdmitted(runCtx, client, key)
		})
	})
}

func (d *Daemon) reopenBranchSharedCalls() *sharedCalls[reopenBranchKey, branchInspection] {
	d.reopenGitMu.Lock()
	defer d.reopenGitMu.Unlock()
	if d.reopenBranches == nil {
		d.reopenBranches = newSharedCalls[reopenBranchKey, branchInspection](&d.life, "reopenBranch")
	}
	return d.reopenBranches
}

func inspectReopenBranchAdmitted(
	ctx context.Context,
	client *attngit.Client,
	key reopenBranchKey,
) (branchInspection, error) {
	repository, branch := key.Repository, key.Branch
	inspection := branchInspection{State: branchStateGone}
	exists, err := client.RefExists(ctx, repository, "refs/heads/"+branch)
	if err != nil {
		return branchInspection{}, err
	}
	if exists {
		inspection.State = branchStateLocal
	} else {
		remotes, listErr := client.ListRemotes(ctx, repository)
		if listErr != nil {
			return branchInspection{}, fmt.Errorf("read remotes of %s: %w", repository, listErr)
		}
		for _, remote := range remotes {
			remoteExists, refErr := client.RefExists(ctx, repository, remote+"/"+branch)
			if refErr != nil {
				return branchInspection{}, refErr
			}
			if !remoteExists {
				continue
			}
			inspection.State = branchStateRemoteOnly
			inspection.Remote = remote
			break
		}
	}
	worktrees, err := client.ObserveWorktrees(ctx, repository)
	if err != nil {
		return branchInspection{}, fmt.Errorf("read worktrees of %s: %w", repository, err)
	}
	for _, worktree := range worktrees {
		if strings.TrimSpace(worktree.Branch) != branch {
			if worktree.Prunable {
				inspection.MissingElsewhere = append(inspection.MissingElsewhere, worktree)
			}
			continue
		}
		inspection.Registered = append(inspection.Registered, worktree.Path)
		if worktree.Prunable {
			inspection.StaleRegistration = true
			continue
		}
		inspection.AlreadyCheckedOut = true
	}
	return inspection, nil
}

func (g scheduledReopenGit) BranchHoldsDirectory(ctx context.Context, repository, branch, subdir string) (bool, error) {
	if subdir == "" {
		return true, nil
	}
	return gitValue(ctx, g.daemon.gitExecution(), reopenGitTask, func(ctx context.Context, client *attngit.Client) (bool, error) {
		return branchHoldsDirectory(ctx, client, repository, branch, subdir)
	})
}

func branchHoldsDirectory(ctx context.Context, client *attngit.Client, repository, branch, subdir string) (bool, error) {
	kind, err := client.Output(ctx, attngit.OpMetadata, repository, "cat-file", "-t", "refs/heads/"+branch+":"+filepath.ToSlash(subdir))
	if err != nil {
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) {
			return false, nil
		}
		return false, err
	}
	return strings.TrimSpace(string(kind)) == "tree", nil
}
