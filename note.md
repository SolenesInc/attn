# New worktrees no longer build the debug attnd from nothing

The Go tests start a debug `attnd`. Each worktree built it in its own folder, and Cargo reuses its work only for sources at the same path. So a new worktree compiled 313 crates before the first Go test ran, also when the landing changed no Rust. In one landing without a Rust change that was 469 of 536 seconds.

Release builds have shared one folder per machine since 2c4e59e89e. Debug builds now do the same, in a folder of their own.

```mermaid
flowchart LR
  subgraph before[Before]
    a[worktree A] --> ta[A/rust/target<br/>313 crates]
    b[worktree B] --> tb[B/rust/target<br/>313 crates]
  end
  subgraph after[After]
    c[worktree A] --> s[one folder of the machine]
    d[worktree B] --> s
  end
```

| ai-sandbox, the debug `attnd` for a new worktree | Seconds | Crates compiled |
|---|---|---|
| From nothing, as before | 509 to 572 | 313 |
| Shared folder, nothing in the crates changed, load 9 | 52 | 1 |
| The same at load 38 to 58 | 122 to 133 | 1 |
| Two commits apart | 139 | 21 |
| 20 commits apart, which includes a change in the lowest crate | 347 to 406 | 22 |

Two gates at once take turns: the second one waited about 50 seconds. The program is byte for byte the one that a build from an empty folder gives.

## Limits

Cargo never deletes what it built for old versions. On a Mac the release folder had grown to 31 GB. Before a build, the store now empties a folder that is over its limit: 16 GB for debug, where one build takes 7.4 GB, and 24 GB for release, where one build with two targets took 11 GB. The next build after that starts from nothing.

A debug build waits for a running release build only when less than 10 GB of memory are available, because the two do not fit on a machine with 16 GB.

In CI nothing changes: a job has one checkout, and its cache keeps `rust/target`.
