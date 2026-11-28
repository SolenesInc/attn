Launcher 2.0 starts a session with one `spawn_session` that carries placement and `worktree` (seed s-c0ak5s, plot s-5pj7w8). This replaces the get_repo_info → create_worktree → spawn chain and its `created` cache.

- With `launch_tile_enabled` on, Enter closes the launcher at once:
  - A refusal shows as a notice.
  - A failed launch whose tile stays shows nothing more, and the start it asked for is remembered.
  - With the setting off, the launcher still waits and says "Starting…". The setting stays off by default.
- Change… on a failed tile opens Launcher 2.0 filled from the failed launch. Its sessions now carry the asked-for `cwd` and `worktree` for this. Enter starts the new session beside the failed one and closes the failed one once the new one is placed.
- A dropped launch removes the worktree its launch made (D18). This covers an unrecorded failure with tiles off, and Close or Change… of a failed tile. The worktree goes only when its owner marker names the session and no other session runs in it. The branch goes only when the launch made it and it hasn't moved. A worktree on an outpost stays. A retry of the same branch no longer hits "already exists".
- C16 / s-7h7f3g: a profile switch right after Enter keeps the start in the pick's profile and desktop.

Checked:
- App wire suite: 2911 pass.
- Daemon `Launch|Worktree|Spawn|Unfinished` tests pass. The three new D18 tests fail with the removal or its other-session guard turned off.
- Packaged-app scenario `native-launcher-one-spawn` on los1, macOS:

![After Enter: the launcher is gone in the same frame](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4276e4482622a301c576fe22f27986e5b35792ce1c24556a11ee6493fd7b29f6.png)
![The tile became the terminal in the new worktree](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eea2f57027680bb348af000299f54eff13a83e39d38a89aff3f2d73841661bbd.png)
[Recording](https://land-feed.caketroll.cloud/m/SolenesInc/attn/67264299c6e3d7162d12c100730d5cb2cd2dddaa6a3077aacb47b79a3a81ae6b.mp4)
