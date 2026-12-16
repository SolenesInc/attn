# Wait for a worktree that is coming back

Fixes three problems with putting back a missing worktree:

- **Mail no longer blocks for good** while a saved worktree is being put back, or while startup settles what a crash left. Attn waits for the return in flight instead of reading those states as "cannot come back".
- **Sessions sharing a worktree** no longer start in it while it is being written. Each machine holds the root it is putting back. A second return of that root waits for the first, and a local start in that directory waits until the return finishes.
- **Seed show and the garden wait view** no longer run Git for a tender whose worktree is gone. They check the directory with a stat, and whether the worktree can come back is checked only when work starts. The trade-off: these views no longer say ahead of time that a worktree can't come back.

This changes one rule from c3ff1628c: a start in a checkout whose restore is still running now waits for that restore and then starts, instead of being refused. A restore that stopped partway is still refused.
