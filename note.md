New agent (⌘N) now always opens the launcher, and every start shows its tile at once. The classic picker and the two experimental settings, Launcher 2.0 and launch tiles, are gone.

When a start fails, its tile shows the steps with the error under the step that failed, plus four buttons: Retry (Enter), Change… (C), Open terminal (T) and Close (Esc). Close removes the worktree the start made, along with whatever its hooks wrote there. It keeps the worktree while a terminal runs in it, and keeps one the start adopted. The tile says which before you press Close. Change… on the same place carries on with the same start, rerunning only the failed step.

Failed start, in the macOS VM, with a plugin hook that fails:

![A failed start's card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/115a1c738d8927db4a07b4994cb0bdd662a10914a037e8fd8c969377dacb08d4.png)
![While a terminal runs in it, Close keeps the worktree](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7bd4b9296eece1b7613fc98ed28eaf19f1cd4d61365d9a8441e9df9f06947a68.png)
![Change… to Codex goes on with the same start](https://land-feed.caketroll.cloud/m/SolenesInc/attn/67b0b2934218b3011d77349e17727b1f038d1a0fd6d2a08497e580407bc25149.png)

[Recording of the walk-through: What's new, the launcher, T, Change… and Close](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fbb7949bb6e2e67add80c584cd7b5ea8f258815cefe047b6978902e4ced918db.mp4)
