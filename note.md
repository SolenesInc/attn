Two agents on one machine can no longer build the test daemon in the same folder at the same moment.

The last landing gave that folder a new lock. Worktrees made in the few hours before it still use the old lock, so with enough free memory an older and a newer worktree could have built there together, and one could have received a program made from the other's code. Nobody has reported it happening.

A build in the shared folder now takes both locks, so old and new worktrees wait for each other. Landings build in their own folders, and wait for such a build only when the machine is short of memory. The second lock can go once no worktree uses the older script.
