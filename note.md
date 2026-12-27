# The gate checks Rust in one clone per machine

Most landings come from a new worktree. There the gate's clippy compiled everything from nothing: 290 to 310 seconds in the median, often the longest step of the gate. It now runs in one clone that all gates of a machine share. Git switches it to the landing's commit and writes only the files that differ, so Cargo keeps the rest.

```mermaid
flowchart LR
  a[worktree A] -->|commit| c[clone for gates<br/>keeps what it compiled]
  b[worktree B] -->|commit| c
  c --> r[make check-rust]
```

| Clippy over attn's Rust, landing-runner, nothing else running | Seconds |
|---|---|
| From nothing, as in a new worktree | 138 |
| The clone last stood six landings back | 64 |
| One edit in `attnd` | 8 |

- One gate at a time uses the clone. The next one says that it waits, and the wait is a step in the gate's times.
- After a gate that was stopped, the next one puts the clone right before it starts.
- A failure names the file in your own worktree.
- The first gate on each machine still starts from nothing.

The build of the Rust tests and of the daemon for the Go tests follow in a second landing.
