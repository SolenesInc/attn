A launch dropped before its terminal started (Close or Change… on a failed launch tile, or the automatic drop after a failed start with launch tiles off) no longer deletes work in the worktree it made. The removal now runs without `--force`: a checkout with modified or untracked files stays with its branch and the daemon logs that it kept it, while a clean one is still removed as plot s-5pj7w8's D18 says.

Trade-off: a later start of the same branch meets the kept worktree and is refused with an error naming its path, until the user commits, cleans or removes it.
