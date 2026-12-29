# Two cleanup tests expect the status that attn now gives

main was red since the worktree cleanup moved to one rule (f562e10a29). Two tests waited for a status that the old rule gave. attn itself was right: both worktrees stay.

| Worktree | Status before | Status now | Reason, unchanged |
|---|---|---|---|
| A process works in it | kept unsaveable | kept in use | "sleep (pid N) works inside it" |
| Putting it back stopped partway | kept unsaveable | not decided | "putting it back stopped partway, so it is yours to delete" |

The old rule tried the removal, and every refusal gave the first status. The new rule sees both cases before it tries.

Both tests now also look at the disk only after the whole cleanup has ended, so a late removal would fail them. Only tests change.
