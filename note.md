# Three more of attnd's unit tests live in attn-store

The third of the landings that take the unit tests out of the daemon's crate, so that a landing compiles the daemon once instead of twice.

Moved to `attn-store`, next to the records that they judge: when an idle worktree may go, what the sweep says about a worktree, and what a look at a pull request means for its session and its watchers.

Nothing behaves differently, and every moved test has the same name and body as before.
