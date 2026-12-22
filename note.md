The hourly worktree sweep now removes landed attn worktrees. It kept every one of them, because attn's own build leaves ignored files (`attn`, `attnd`, `third_party/`…) that nothing proved a build makes again.

- **New file, `.attn/rebuildable`:** a repository lists the ignored paths its builds make again. attn reads it from the branch the repository merges into, so older worktrees are covered. Removing a worktree deletes those paths without saving them. If a build starts leaving a new ignored file, add it there.
- **Worktrees inside worktrees:** one under `native/target` used to be deleted with the folder around it, along with any commits it held. It now keeps its parent, unless its path is declared and its commits are on a branch.
- **Rebase and squash landings** count as merged even when `main` had moved on.
- The mock GitHub server exits after an hour without a request, so one left behind stops holding its worktree.
