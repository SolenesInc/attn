# Routed launcher, behind repository_resolver_enabled

With the experimental setting on, the native launcher lists each repository once across every machine instead of one row per machine's recent. Enter starts it with no machine named, and the home picks the machine, finding or cloning the repository there. → opens the repository's places: **Auto**, each machine's clones, **clone here** where it is missing, and why a machine shows none. ⌘P pins the repository to a machine (◆) and ⌘D makes a clone its machine's default (★); Linux uses Ctrl+Shift+P and Ctrl+Shift+D. Inside the launcher these chords shadow Open file and Split, which cannot run there. `<machine>:name` still places one start. With the setting on, the pull request picker asks `repository_resolve` for the clone instead of assuming `{projects}/{name}`. When the home has no clone, that request clones it before the session's tile appears, so the clone shows no progress yet; giving a spawn both `repository` and `worktree` fixes that, and promotion needs it anyway.

With the setting off, the launcher and the picker are unchanged.

`ensure_repo` is gone from the protocol; nothing called it. Checking out an existing `origin/<branch>` now fetches that branch first, so a pull request branch pushed after the last fetch opens without `clone_url`.

Trade-off: with the setting on, the rows wait for `repositories_read`. Measured on oma with two outposts: about 0.57 s to the first row with every machine answering, the same as today's launcher (about 0.61 s on that saturated machine), and about 1.08 s with one outpost stalled.

![Routed rows](https://land-feed.caketroll.cloud/m/SolenesInc/attn/19d1977691f5e5c33adb1cb952c6fc2a3a0201197341b2092734b0660093945c.png)
![Places](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b43a19a9547244e77985d52956c549f5f3f22eb3cc4bf5e8de88166de8f908bf.png)

[Recording: a routed start, then a pinned one, with two outposts](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dc7e05ccb1e881e3af129b113c17f2ba97011ec9865f62f6719f4a374492d6ea.mp4)
