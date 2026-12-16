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

const delegationWorktreeOwnerFile = git.DelegationOwnerFile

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
	if contents, err := os.ReadFile(path); err == nil && strings.TrimSpace(string(contents)) != token {
		return fmt.Errorf("worktree %s carries another owner's marker; %w, so it was left untouched", worktreePath, errWorktreeUnclaimed)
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
	return d.createOwnedWorktree(ctx, msg.MainRepo, msg.Owner, worktreeRequest{
		branch: msg.Branch, startingFrom: protocol.Deref(msg.StartingFrom), requestedPath: protocol.Deref(msg.Path),
	})
}

func (d *Daemon) createWorktreeFromBranchHere(ctx context.Context, msg protocol.CreateWorktreeFromBranchMessage) (protocol.WorktreeCreation, error) {
	return d.createOwnedWorktree(ctx, msg.MainRepo, msg.Owner, worktreeRequest{branch: msg.Branch, existing: true, fetch: protocol.Deref(msg.Fetch), requestedPath: protocol.Deref(msg.Path)})
}

func (d *Daemon) createOwnedWorktree(ctx context.Context, repo string, owner *protocol.DelegationWorktreeOwner, r worktreeRequest) (protocol.WorktreeCreation, error) {
	result := protocol.WorktreeCreation{}
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(ctx, func(protection foregroundCleanupProtection) error {
		ctx := protection.Context()
		mainRepo, err := d.resolveWorktreeRepository(ctx, repo)
		if err != nil {
			return err
		}
		r.mainRepo, r.recovering = mainRepo, owner != nil && owner.Recovering
		path, branch, putBack := "", r.localBranch(), false
		if owner != nil {
			if path, err = d.adoptOwnedWorktree(ctx, mainRepo, branch, r.requestedPath, owner); err != nil {
				return err
			}
		}
		if path == "" {
			if err := d.dispatchWorktreeHooks(ctx, worktreeBeforeCreateSurface, r.beforeCreate()); err != nil {
				return err
			}
			made, err := d.makeWorktree(ctx, protection, r)
			if err != nil {
				return err
			}
			path, branch, putBack = localMachine().canonicalize(made.path).path, made.branch, made.putBack
		}
		claimedBranch, err := d.claimWorktree(ctx, path, r.localBranch(), r.requestedPath, owner)
		if err != nil {
			return err
		}
		result.Path, result.Branch = path, claimedBranch
		if putBack {
			return nil
		}
		return d.dispatchWorktreeAfterCreateHooks(ctx, mainRepo, path, branch)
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
