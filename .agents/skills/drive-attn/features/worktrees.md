# Worktrees

Agents work in Git worktrees, and attn keeps those worktrees from piling up. Once an hour, attn saves and removes each worktree that has been idle for a week when nothing holds it. In the Worktrees list, you can see every worktree, check why attn keeps it, and restore worktrees that were removed.

- **People:**
  - "Open worktrees" in the palette opens the Worktrees list in the ledger. "Show worktree" on a session's row in Sessions opens Worktrees at that session's worktree ([ledger.md](ledger.md)).
  - In the launcher's Where list, you can make a worktree from the default branch, or from the branch that the main checkout is on, start a session in an existing worktree, or delete the highlighted worktree when it is clean and no session works in it ([agent-launch.md](agent-launch.md)). "New worktree session" on a pull request card also makes a worktree ([pull-requests.md](pull-requests.md)).
  - Before a machine's first cleanup of unmerged worktrees, the notification "Worktree cleanup on <machine>" lists the worktrees that will be removed.
  - In **Settings → Files and locations**, you can turn cleanup on or off, set the number of idle days, and choose whether cleanup may remove worktrees with unfinished changes.
  - In your own shell, you can run `attn worktree`.
- **Agents:** agents run `attn worktree`, and `attn delegate` makes a worktree for a delegate ([delegation.md](delegation.md)).
- **Triggers:** each machine runs a cleanup pass every hour. Resuming a session whose worktree is gone restores the worktree ([ledger.md](ledger.md)).

## Differs

- **What attn tracks:** once attn makes a worktree in a repository, attn tracks that repository and lists all of its worktrees. attn keeps tracking the repository until its folder is gone, even after its last worktree is gone.
- **What cleanup keeps:** cleanup keeps a worktree that you pinned, that a live session or a program works in, that Git has locked, that has a Git operation in progress, or that is on no branch. Cleanup also keeps a worktree with unfinished changes or with something that attn cannot save. An open seed does not keep its worktree.
- **Unfinished changes:** when a worktree has unfinished changes, cleanup saves those changes and removes the worktree only when the setting allows doing so and at least 10 GB stays free on the volume.
- **Ignored files:** cleanup drops build output that a build or an install recreates, such as `node_modules` with its manifest beside it. A repository's `.attn/rebuildable` file can list more build output, and attn reads that file from the branch that the repository merges into, not from the worktree. Any other ignored file, such as `.env`, keeps the worktree from being removed.
- **Merged and unmerged branches:** cleanup removes worktrees on both merged and unmerged branches. The difference matters only before a machine's first cleanup of unmerged worktrees: unmerged worktrees wait three days after the warning, and merged worktrees are removed on the next pass.
- **Low disk space:** while a volume has less than 12 GB free, worktrees on that volume that have been idle for at least three days may be removed early. Cleanup removes the worktrees that have been idle longest first, until 12 GB is free again.
- **Closing sessions on delete:** if you close sessions when you delete a worktree, attn closes only the sessions in your own profile. A session in another profile keeps the worktree.
- **While cleanup runs:** a cleanup pass ends early when attn makes, deletes, restores, pins or unpins a worktree, starts a session, or changes a seed. The worktrees that the pass had not reached wait for the next one.
- **After a removal:** attn writes a note on each seed that was worked on in the worktree.
- **Several saves at one path:** each time a worktree at the same path is removed, attn makes a separate save with its own row. The commands that the list prints then identify each save with `--generation`.
- **Profiles:** worktrees belong to the machine, but a profile sees a worktree only when one of its sessions worked there or when no session did. The same rule decides which profiles see the worktree's unfinished changes and a save that cleanup made. When you delete a worktree yourself, the save belongs to your profile alone. In a shell outside attn, name the profile when you have more than one.
- **Outposts:** each outpost cleans up its own worktrees and has its own switches for cleanup and for unfinished changes, while the number of idle days comes from the home. An outpost asks the home which worktrees are in use and removes nothing without an answer. The Worktrees list shows an outpost's worktrees only when you open the list from that outpost's warning. A chip then names the outpost, and each row offers only "Keep" or "Unpin" ([outposts.md](outposts.md)).
- **Plugins:** a plugin can make and remove worktrees in place of Git. A worktree that a plugin set up stays on disk unless the plugin can save and restore its setup.
- **Restart:** tracked repositories, pins, saves, and the log of removals survive every restart.

## Traps

- With `ATTN_WORKTREE_SWEEP_IDLE_DAYS=0`, cleanup removes every worktree that nothing holds across every repository the instance tracks. Before you set that variable, make sure the instance tracks only repositories you made for the check.
- `attn worktree refresh` and "refresh" in the Worktrees list run a full cleanup pass and remove any worktrees that cleanup may remove, even though the help says only that the command refreshes state.
- Known fault: `attn worktree delete` prints "deleted" and exits 0 for a path that does not exist, so a mistyped path looks like a success. Check the folder and `attn worktree log` instead.
- Deleting a worktree with `--close-sessions` or "Close sessions and delete" proceeds even while a program works in the worktree, so that program keeps running in a folder that is gone.
- Once a machine has removed an unmerged worktree, that machine never shows the cleanup warning again. To see the warning on such an instance, start a daemon with a scratch folder as `HOME` so that the daemon starts as a new machine.
- An empty commit does not make a branch count as unmerged, because attn compares contents. Commit a file instead.
- A worktree that is still on disk right after a refresh proves nothing, because the cleanup pass runs in the background and handles repositories one after another, in the order of their paths. The pass also writes down what keeps each worktree before it removes any. Wait until the pass has decided on a new, clean worktree in a repository that sorts later.
- Cleanup trusts what it read inside a worktree for a day, or until someone uses the worktree. As a result, a worktree that cleanup kept because of an ignored file still stays after you declare that file in `.attn/rebuildable`. Make a new worktree instead.
- A worktree row shows no merged state until the worktree has been idle for the full idle window.
- Cleanup keeps a worktree you added with `git worktree add` until an attn session has worked in it or a seed has been worked on there. `attn worktree keep` also refuses that worktree until a refresh has listed it.
- Working but wrong: `attn worktree list` tells you to run a refresh when a repository is missing, but a refresh never starts tracking a repository.
- Unless its fixture sets `"resumable": true`, the mock agent writes `.attn-mock-agent` in its folder, and those files keep the worktree from being removed. Ignore that folder in Git and declare it in `.attn/rebuildable`.
- Each live session adds a "Go to" action to a worktree row, so the number key for "Delete" changes. Read the row's menu before you press a number key.
- On macOS, `/tmp` is a symbolic link, while attn prints real paths, so resolve your folder's path with `pwd -P`.

## By hand

- **Low disk space:** this check needs a volume with less than 12 GB free and a worktree on that volume that has been idle for at least three days but less than the idle window. After a refresh, `attn worktree log` reports low space as the reason, and worktrees used within three days stay on disk.
- **An outpost's warning:** this check needs a paired outpost whose daemon runs with zero idle days and has never removed an unmerged worktree ([outposts.md](outposts.md)). The warning on the home names the outpost. Pressing a worktree in that warning opens the Worktrees list with the outpost's chip, and pressing "Keep all" pins the worktrees on the outpost.
- **A removal that stopped partway:** this check needs a daemon that dies while it deletes a large worktree. The saved worktree's row then offers "Finish removal", which deletes the rest of the folder.
- **A worktree that a plugin set up:** this check needs a plugin that handles `worktree.create`. While the plugin does not also handle `worktree.capture` and `worktree.restore`, cleanup keeps the worktree.
