Self-update is no longer experimental and has no switch: every install shows **Settings → Updates** and the palette's **Update attn** wherever attn can update itself, and `attn update` answers everywhere. A migration deletes the stored `self_update_enabled` row, so a home that had turned it off gets self-update too. `make install INSTANCE=<name>` with a running daemon now always goes through the update run; on a named instance with no outposts the install step took 0.51 s through the run against 0.12–0.27 s for `make install-staged` (s-dhmp33 C4).

![Settings → Updates on an instance that had stored false](https://land-feed.caketroll.cloud/m/SolenesInc/attn/011cf8f98df2d35a07b2e28d08d19934a08852c17a66ceb202976bbb0e10e5db.png)

![suwx-palette](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d7acb59faf1af834349e1dd9afd92a547ffc9d8025a9aede590bf4078a0da026.png)
