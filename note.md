# Routed launcher corrections, behind repository_resolver_enabled

With the setting on, the pull request picker now sends one `spawn_session` naming the repository and an existing `origin/<branch>` worktree (D32). The launch's repository step finds or clones the repository where the home routes it, and the worktree step fetches and checks the branch out, so a cold clone shows on the launch tile with its progress, failure and Retry. The picker no longer asks `repository_resolve` first.

```mermaid
flowchart LR
  P[PR picker] -->|spawn_session: repository + worktree| R[repository step: find or clone]
  R --> W[worktree step: fetch origin/branch, check out]
  W --> T[terminal]
```

Only those routed checkouts fetch the branch first; with the setting off the picker is back to the single fetch its `clone_url` path makes. `create_worktree_from_branch` gains an optional `fetch` so an outpost does the same.

Also in the routed launcher: Change… on a failed routed start retries it only when you start the same repository (`SessionLaunch.repository`); Enter pressed before the repositories arrive starts the first row once they do; a mixed-case `owner/name` pin shows ◆ and unpins, since typed identities are lowercase like the daemon's; and the tips card describes the routed launcher. `WebSocketEvent` loses `ensure_repo`'s leftover `target_path` and `cloned`.

![Routed tips card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/da5cc0a04295323c19a8002e1449e2dec360a624785009005e63bef4e0dbcd92.png)
