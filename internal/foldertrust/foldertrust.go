package foldertrust

import (
	"path/filepath"
	"slices"

	"github.com/victorarias/attn/internal/git"
)

// Worked is where agents of a profile started a conversation: the folders and the origins of their repositories.
type Worked struct {
	Directories []string `json:"directories,omitempty"`
	Origins     []string `json:"origins,omitempty"`
}

// Trusts reports whether the user is known to trust dir: it is at or under a trusted root, or an agent worked in it, in its repository, or in a clone with the same origin.
func Trusts(dir string, roots []string, worked Worked, originOf func(repository string) string) bool {
	dir = git.CanonicalizePath(dir)
	if slices.ContainsFunc(roots, func(root string) bool { return root != "" && within(git.CanonicalizePath(root), dir) }) ||
		slices.Contains(worked.Directories, dir) {
		return true
	}
	top := git.RepositoryTop(dir)
	if top == "" {
		return false
	}
	worktrees := git.RepositoryWorktrees(top)
	if slices.ContainsFunc(worked.Directories, func(directory string) bool {
		return slices.ContainsFunc(worktrees, func(worktree string) bool { return within(worktree, directory) })
	}) {
		return true
	}
	if len(worktrees) == 0 {
		return false
	}
	origin := originOf(worktrees[0])
	return origin != "" && slices.Contains(worked.Origins, origin)
}

func within(folder, path string) bool {
	rel, err := filepath.Rel(folder, path)
	return err == nil && (rel == "." || filepath.IsLocal(rel))
}
