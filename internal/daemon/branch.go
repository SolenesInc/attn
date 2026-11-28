package daemon

import (
	"context"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) doCreateWorktreeFromBranch(msg *protocol.CreateWorktreeFromBranchMessage) (string, error) {
	result, err := Call[protocol.WorktreeCreation](context.Background(), d.router(), *msg)
	if err == nil && result.Error != nil {
		err = errors.New(*result.Error)
	}
	return result.Path, err
}

func (d *Daemon) doCreateWorktreeFromBranchProtected(protection foregroundCleanupProtection, msg *protocol.CreateWorktreeFromBranchMessage) (string, error) {
	mainRepo, err := d.resolveWorktreeRepository(protection.Context(), msg.MainRepo)
	if err != nil {
		return "", err
	}
	return d.createWorktreeWithHooks(protection, worktreeRequest{mainRepo: mainRepo, branch: msg.Branch, existing: true, requestedPath: protocol.Deref(msg.Path)})
}

func (d *Daemon) handleCreateWorktreeFromBranchWS(client *wsClient, msg *protocol.CreateWorktreeFromBranchMessage) {
	d.life.Go("handleCreateWorktreeFromBranchWS", func() {
		path, err := d.doCreateWorktreeFromBranch(msg)
		result := protocol.CreateWorktreeResultMessage{
			Event:     protocol.EventCreateWorktreeResult,
			RequestID: msg.RequestID,
			Path:      protocol.Ptr(path),
			Success:   err == nil,
		}
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
			d.logf("Create worktree from branch failed for %s: %v", msg.Branch, err)
		} else {
			d.logf("Create worktree from branch succeeded: %s at %s", msg.Branch, path)
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleGetRepoInfoWS(client *wsClient, msg *protocol.GetRepoInfoMessage) {
	d.life.Go("handleGetRepoInfoWS", func() {
		result, err := Call[protocol.GetRepoInfoResultMessage](context.Background(), d.router(), *msg)
		if err != nil {
			result = protocol.GetRepoInfoResultMessage{Event: protocol.EventGetRepoInfoResult, Error: protocol.Ptr(err.Error())}
		}
		result.RequestID = msg.RequestID
		d.sendToClient(client, &result)
	})
}

func (d *Daemon) readRepoInfoHere(ctx context.Context, msg protocol.GetRepoInfoMessage) (protocol.GetRepoInfoResultMessage, error) {
	repo := localMachine().canonicalize(msg.Repo).path
	type repoInfo struct {
		currentBranch string
		commitHash    string
		commitTime    string
		defaultBranch string
		worktrees     []git.WorktreeEntry
		worktreesErr  error
	}
	info, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskRepositoryInfo, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (repoInfo, error) {
		currentBranch, runErr := client.GetCurrentBranch(ctx, repo)
		if runErr != nil {
			return repoInfo{}, runErr
		}
		commitHash, commitTime := client.GetHeadCommitInfo(ctx, repo)
		defaultBranch, runErr := defaultStartingPoint(ctx, client, repo, currentBranch)
		if runErr != nil {
			return repoInfo{}, runErr
		}
		listedWorktrees, worktreesErr := client.ObserveLiveWorktrees(ctx, repo)
		return repoInfo{currentBranch: currentBranch, commitHash: commitHash, commitTime: commitTime, defaultBranch: defaultBranch, worktrees: listedWorktrees, worktreesErr: worktreesErr}, nil
	})
	if err != nil {
		return protocol.GetRepoInfoResultMessage{}, err
	}

	var worktrees []protocol.Worktree
	if info.worktreesErr != nil {
		worktrees = storedWorktreesAsProtocol(d.store.ListWorktreesByRepo(repo))
	} else {
		worktrees = d.listedWorktreesAsProtocol(repo, info.worktrees)
	}
	return protocol.GetRepoInfoResultMessage{
		Event: protocol.EventGetRepoInfoResult,
		Info: &protocol.RepoInfo{
			Repo:              repo,
			CurrentBranch:     info.currentBranch,
			CurrentCommitHash: info.commitHash,
			CurrentCommitTime: info.commitTime,
			DefaultBranch:     info.defaultBranch,
			Worktrees:         worktrees,
		},
		Success: true,
	}, nil
}

// defaultStartingPoint is where a new worktree of repo starts when nothing names a point: its
// default branch's remote ref, else that local branch, else the branch checked out now.
func defaultStartingPoint(ctx context.Context, client *git.Client, repo, currentBranch string) (string, error) {
	branch, err := client.GetDefaultBranch(ctx, repo)
	if err != nil {
		return "", err
	}
	for _, ref := range []string{"origin/" + branch, branch} {
		exists, err := client.RefExists(ctx, repo, ref)
		if err != nil {
			return "", err
		}
		if exists {
			return ref, nil
		}
	}
	return currentBranch, nil
}

func (d *Daemon) handleEnsureRepoWS(client *wsClient, msg *protocol.EnsureRepoMessage) {
	d.life.Go("handleEnsureRepoWS", func() {
		result := &protocol.WebSocketEvent{
			Event:      protocol.EventEnsureRepoResult,
			TargetPath: protocol.Ptr(msg.TargetPath),
		}

		cloned, err := gitValue(context.Background(), d.gitExecution(), gitTask{Kind: gitTaskBranch, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (bool, error) {
			cloned, runErr := client.EnsureRepo(ctx, msg.CloneURL, msg.TargetPath)
			if runErr != nil {
				return false, runErr
			}
			if runErr = client.FetchRemotes(ctx, msg.TargetPath); runErr != nil {
				return cloned, fmt.Errorf("repo exists but fetch failed: %w", runErr)
			}
			return cloned, nil
		})
		if err != nil {
			result.Success = protocol.Ptr(false)
			result.Error = protocol.Ptr(err.Error())
			result.Cloned = protocol.Ptr(false)
			d.logf("EnsureRepo failed for %s: %v", msg.TargetPath, err)
			d.sendToClient(client, result)
			return
		}

		result.Success = protocol.Ptr(true)
		result.Cloned = protocol.Ptr(cloned)
		if cloned {
			d.logf("EnsureRepo cloned %s to %s", msg.CloneURL, msg.TargetPath)
		} else {
			d.logf("EnsureRepo found existing repo at %s, fetched remotes", msg.TargetPath)
		}
		d.sendToClient(client, result)
	})
}
