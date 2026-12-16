The worktree cleanup preview no longer reports idle worktrees as "used 0 days ago" after git's reflog expiry (gc or automatic maintenance), and no longer treats a `REBASE_HEAD` left by a finished rebase as a rebase under way. A delete now accepts such a checkout too.

Last Git use comes from the time of the last HEAD reflog entry, not from the log file's mtime, which git rewrites on expiry.
