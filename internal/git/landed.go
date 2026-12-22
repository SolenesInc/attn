package git

import (
	"context"
	"errors"
	"maps"
	"os/exec"
	"strings"
)

var landedProbeDates = map[string]string{
	"GIT_AUTHOR_DATE":    "2000-01-01T00:00:00Z",
	"GIT_COMMITTER_DATE": "2000-01-01T00:00:00Z",
}

// LandedAsPatches reports whether base holds the changes of ref under other commits: each commit
// on its own, as a rebase lands them, or all of them as one, as a squash does.
func (c *Client) LandedAsPatches(ctx context.Context, repoDir, base, ref string) (bool, error) {
	fork, err := c.Output(ctx, OpMetadata, repoDir, "merge-base", base, ref)
	if err != nil {
		if cause := context.Cause(ctx); cause != nil {
			return false, cause
		}
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) && exitErr.ExitCode() == 1 {
			return false, nil
		}
		return false, err
	}
	merges, err := c.Output(ctx, OpMetadata, repoDir, "rev-list", "--merges", "--count", base+".."+ref)
	if err != nil {
		return false, err
	}
	if strings.TrimSpace(string(merges)) == "0" {
		landed, err := c.everyPatchOn(ctx, repoDir, base, ref)
		if err != nil || landed {
			return landed, err
		}
	}
	env := maps.Clone(savedCheckoutIdentity)
	maps.Copy(env, landedProbeDates)
	squashed, err := c.outputWithEnv(ctx, OpMetadata, repoDir, env, nil, "commit-tree", ref+"^{tree}", "-p", strings.TrimSpace(string(fork)), "-m", "the changes of a branch as one commit")
	if err != nil {
		return false, err
	}
	return c.everyPatchOn(ctx, repoDir, base, strings.TrimSpace(string(squashed)))
}

func (c *Client) everyPatchOn(ctx context.Context, repoDir, base, ref string) (bool, error) {
	out, err := c.Output(ctx, OpMetadata, repoDir, "cherry", base, ref)
	if err != nil {
		return false, err
	}
	commits := strings.Fields(string(out))
	for i := 0; i < len(commits); i += 2 {
		if commits[i] != "-" {
			return false, nil
		}
	}
	return len(commits) > 0, nil
}

func (c *Client) OnSomeBranch(ctx context.Context, repoDir, commit string) (bool, error) {
	out, err := c.Output(ctx, OpMetadata, repoDir, "for-each-ref", "--count=1", "--contains", commit, "refs/heads", "refs/remotes")
	return strings.TrimSpace(string(out)) != "", err
}
