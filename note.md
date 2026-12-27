Building the daemon for tests no longer starts almost from the beginning because the build before it used a different `cargo`.

All worktrees of a machine build the debug daemon in one shared folder, one after another. Some agents start Cargo through mbx, the tool that shares compiled crates, and others start plain Cargo, because their `PATH` is older. mbx names its own C compiler in `HOST_CC`. When that name changes, Cargo builds every C library again (SQLite, the TLS library, QuickJS) and then nearly all of attn on top of them.

```mermaid
flowchart LR
  A[worktree with mbx] -->|HOST_CC = mbx| F[(shared build folder)]
  B[worktree without mbx] -->|HOST_CC unset| F
  F --> R[each switch: C libraries and attn's crates again]
```

Seen on ai-sandbox on 27 December, in the order they ran:

| Build in the shared folder | Compiled again | Time |
|---|---|---|
| through mbx, C libraries built again | 52 units | 439 s |
| through mbx, right after it | 1 unit | 35 s |
| through mbx, right after that | 1 unit | 43 s |

Builds in the shared folder now always use plain Cargo, also when the caller has mbx. The folder already keeps what mbx would share. All other builds use mbx as before.

The folder has a new name, `~/.cache/attn/attnd-build`, so worktrees with the older script do not switch it back. The first build in it starts from nothing. The old `rust-attnd-build` folders can be deleted once no worktree uses the older script.
