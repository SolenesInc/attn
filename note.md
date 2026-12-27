Removes a test script that nothing uses any more.

`scripts/warm-view-proof` compared two ways of building attn in a new worktree. It was the groundwork for starting every new worktree from a finished build of `main`. That plan is dropped, because a new worktree now gets its first daemon in 7 seconds without it. No other file on `main` names the script.
