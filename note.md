Repairs two red native acceptance scenarios on main (run 46193794723).

- **native-launch-tile** passed but leaked `outposts_enabled`: the runner restores settings before cleanups, and removing the outpost turns outposts back on. Its cleanups now put the setting back as they found it.
- **native-home-desktop** required an existing Desktop 1, which an earlier scenario in the shard can close. It now gets Desktop 1 from the digit, which creates a missing numbered desktop.

Checked on attn-linux: both failed on HEAD in a serial matrix after native-delegation-chain, and both pass after the fix, in that matrix and each alone.
