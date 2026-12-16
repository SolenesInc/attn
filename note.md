# Discard saved worktrees, and recover them from the app

**Discard (CLI first).** `attn worktree discard <path>` drops a saved worktree's ref and record and keeps the branch. It first lists what only the save holds: commits no branch, remote or tag reaches, and saved files that differ from the commit. It discards only with `--confirm <token>` for exactly that loss, and only for the profile whose sessions worked there. A save whose snapshot is gone is forgotten, and its ref is left alone. A restore that a crash left half done can now be put back with Restore once its path is free.

**Worktrees list in the app.**
- Saved worktrees show under their repository, with Restore, Finish removal and Discard… (which lists the loss, then Discard for good).
- When another checkout holds the branch, a separate "Show <checkout>" appears.
- Delete is one step and never forces. A dirty worktree's refusal lists its files and the local-Git cost, and "Save changes and delete" sends only that preview's token.
- The cleanup preview runs in the background with progress, and a tab hop no longer drops it.
- The launcher's ⌘⌫ deletes directly; the y/n confirmation is gone.
- Settings gains the off-by-default "Save unfinished changes before removing" switch.

Saved, pinned, busy and conflicting rows:
![Worktrees list](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8f2e383fe65f63a7d2bd90a1541922828b46982d465d787f27d69012e441eb06.png)

A saved row whose branch is checked out elsewhere:
![Saved row, branch held elsewhere](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dc1b330b47bed308579e347e90cd077a128a1c35150b6e78056373f3659b91ee.png)

Discard shows the loss first:
![Discard preview](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bd0ae5f52ab492fe001d64ee4106da27087a5a75fa355d41354791e6fc64e4e4.png)

A dirty delete names its files and the local-Git cost:
![Delete refused with unsaved changes](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8990ac1aaddf761b343ed1882620d52d9cf3ecde0a1a1bd7c751ed64752c6775.png)

⌘⌫ in the launcher deletes in one key, with no confirmation:
![Launcher after delete](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7e7a1e370cb37c0fb6403725a8b93cb28b01f0d592f426ce6a3be914650c508f.png)
