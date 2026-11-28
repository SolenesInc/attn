package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

const delegationWorktreeOwnerFile = "attn-delegation-owner"

func (d *Daemon) delegationWorktreeOwnerPath(worktreePath string) (string, error) {
	out, err := d.gitOutput(context.Background(), delegationGitTask, git.OpMetadata, worktreePath, "rev-parse", "--git-path", delegationWorktreeOwnerFile)
	if err != nil {
		return "", fmt.Errorf("resolve delegation worktree owner marker: %w", err)
	}
	path := strings.TrimSpace(string(out))
	if path == "" {
		return "", fmt.Errorf("resolve delegation worktree owner marker: git returned an empty path")
	}
	if !filepath.IsAbs(path) {
		path = filepath.Join(worktreePath, path)
	}
	return filepath.Clean(path), nil
}

func (d *Daemon) writeDelegationWorktreeOwner(worktreePath, token string) error {
	path, err := d.delegationWorktreeOwnerPath(worktreePath)
	if err != nil {
		return err
	}
	if err := os.WriteFile(path, []byte(token+"\n"), 0o600); err != nil {
		return fmt.Errorf("write delegation worktree owner marker: %w", err)
	}
	return nil
}

func (d *Daemon) verifyDelegationWorktreeOwner(worktreePath, token string) error {
	path, err := d.delegationWorktreeOwnerPath(worktreePath)
	if err != nil {
		return err
	}
	contents, err := os.ReadFile(path)
	if err != nil {
		return fmt.Errorf("read delegation worktree owner marker: %w", err)
	}
	if token == "" || strings.TrimSpace(string(contents)) != token {
		return fmt.Errorf("delegation worktree owner marker does not match")
	}
	return nil
}

func (d *Daemon) createWorktreeHere(ctx context.Context, msg protocol.CreateWorktreeMessage) (protocol.WorktreeCreation, error) {
	return d.createOwnedWorktree(ctx, msg.MainRepo, msg.Branch, msg.Path, msg.Owner, func(protection foregroundCleanupProtection) (string, error) {
		return d.doCreateWorktreeProtected(protection, &msg)
	})
}

func (d *Daemon) createWorktreeFromBranchHere(ctx context.Context, msg protocol.CreateWorktreeFromBranchMessage) (protocol.WorktreeCreation, error) {
	branch := worktreeRequest{branch: msg.Branch, existing: true}.localBranch()
	return d.createOwnedWorktree(ctx, msg.MainRepo, branch, msg.Path, msg.Owner, func(protection foregroundCleanupProtection) (string, error) {
		return d.doCreateWorktreeFromBranchProtected(protection, &msg)
	})
}

func (d *Daemon) createOwnedWorktree(ctx context.Context, repo, branch string, path *string, owner *protocol.DelegationWorktreeOwner, create func(foregroundCleanupProtection) (string, error)) (protocol.WorktreeCreation, error) {
	result := protocol.WorktreeCreation{}
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(ctx, func(protection foregroundCleanupProtection) error {
		if owner != nil {
			adopted, err := d.adoptOwnedWorktree(protection.Context(), repo, branch, protocol.Deref(path), owner)
			if err != nil || adopted != "" {
				result.Path, result.Branch = adopted, branch
				return err
			}
		}
		createdPath, err := create(protection)
		if createdPath == "" {
			return err
		}
		result.Path = localMachine().canonicalize(createdPath).path
		if err != nil {
			return err
		}
		result.Branch, err = d.claimWorktree(ctx, result.Path, branch, protocol.Deref(path), owner)
		return err
	})
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result, nil
}

// claimWorktree reads the branch a new worktree checked out and, for an owned one, checks it is the
// one asked for and writes the owner's token into it.
func (d *Daemon) claimWorktree(ctx context.Context, path, branch, requestedPath string, owner *protocol.DelegationWorktreeOwner) (string, error) {
	if owner != nil && requestedPath != "" && path != localMachine().canonicalize(requestedPath).path {
		return "", fmt.Errorf("worktree provider returned %s, expected requested path %s; checkout was left in place", path, requestedPath)
	}
	current, _ := gitValue(ctx, d.gitExecution(), delegationGitTask, func(ctx context.Context, client *git.Client) (string, error) {
		return client.GetCurrentBranch(ctx, path)
	})
	if owner == nil {
		return current, nil
	}
	if current != branch {
		return current, fmt.Errorf("worktree provider returned branch %q at %s, expected %q; checkout was left in place", current, path, branch)
	}
	return current, d.writeDelegationWorktreeOwner(path, owner.Token)
}

var errWorktreeUnclaimed = errors.New("ownership cannot be proven")

// adoptOwnedWorktree answers the path of a worktree an interrupted earlier run of the same owner
// made, or nothing when none is there yet. Any other checkout at the path is refused.
func (d *Daemon) adoptOwnedWorktree(ctx context.Context, repo, branch, path string, owner *protocol.DelegationWorktreeOwner) (string, error) {
	if path == "" {
		path = localMachine().canonicalize(git.GenerateWorktreePath(repo, branch)).path
	}
	info, err := os.Stat(path)
	if os.IsNotExist(err) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("inspect worktree path: %w", err)
	}
	if !info.IsDir() {
		return "", fmt.Errorf("worktree path already exists and is not branch %q: %s", branch, path)
	}
	if pathRepo, pathErr := d.resolveMainRepo(ctx, delegationGitTask, path); pathErr == nil && localMachine().canonicalize(pathRepo).path != localMachine().canonicalize(repo).path {
		return "", fmt.Errorf("repository placement conflict: selected repository resolves to %s, but --worktree-path resolves to %s; choose a worktree path from the selected repository", repo, pathRepo)
	}
	if !owner.Recovering {
		return "", fmt.Errorf("worktree %s already exists; creation cannot be reinterpreted as checkout reuse", path)
	}
	if err := d.verifyDelegationWorktreeOwner(path, owner.Token); err != nil {
		return "", fmt.Errorf("worktree %s appeared while its creation was interrupted; %w (%v), so it was left untouched", path, errWorktreeUnclaimed, err)
	}
	wt := d.readWorktreeFromGit(ctx, path)
	if wt == nil || strings.TrimSpace(wt.Branch) != branch {
		return "", fmt.Errorf("worktree path already exists and is not branch %q: %s", branch, path)
	}
	return path, nil
}
