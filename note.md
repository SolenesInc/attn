# Missing worktrees come back before work starts in them

A session whose worktree is gone now gets it back before anything starts there, from a revive, a reload, a terminal shown again, a recovery after restart, a handover, or a new worktree asked for on the saved branch at the saved path. A saved checkout cannot be skipped. A new worktree at its path on another branch is refused, and so is a new branch there.

- **Crashes:** a save or restore cut off by a daemon crash is settled when the daemon starts, before anything else can touch it. Until then, reopen and delete say the checkout is still settling.
- **Outposts:** an outpost that stops answering while it puts a worktree back is given up after 15 minutes (a tripwire well past the measured worst case, under a minute for a 100k-file worktree). The outpost still finishes the restore.
- **Seed mail:** mail to a waiting tender whose worktree cannot come back now charges the mail's tries only when the worktree's machine refuses the return (the new `ReopenWorktreeResult.refused`). A full disk, a stalled outpost or a failed hook retries every 5 minutes without a charge, and each new reason is noted on the seed once. The trade-off: a permanent git error after a positive verdict keeps retrying visibly instead of blocking.
- A restore whose files cannot all be written takes the worktree back out, so it never leaves a half-written checkout.
- Test harness: the stack daemon's file-size limit no longer applies to the whole test process.
