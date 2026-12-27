# The gate builds the Rust tests and the daemon in one clone per machine

Clippy has run in a clone that all gates of a machine share since 7b7b83d237. The other two long Rust steps now do the same, in a second clone: the build of the Rust tests, and the debug `attnd` that the Go tests start.

```mermaid
flowchart LR
  w[the landing's worktree] -->|commit| c1[clone: clippy]
  w -->|commit| c2[clone: tests]
  c2 --> d[debug attnd] --> s[build store] --> g[Go tests]
  c2 --> r[Rust tests]
```

| landing-runner, nothing else running | From nothing, as in a new worktree | Clone six landings back | After a small edit |
|---|---|---|---|
| Clippy | 138 s | 64 s | 8 s |
| Debug `attnd` | 187 s | 73 s | 14 s |
| Rust tests of attnd and two crates | 244 s | 96 s | 18 s |

In real gates on busy machines these steps took up to 376, 908 and 662 s.

- The debug `attnd` builds first, so the Go tests run while the Rust tests build. When the store already has it, the gate takes no clone for it.
- The clones use mbx where the machine has it, and plain Cargo elsewhere. Switching between the two made Cargo build most crates again.
- One gate per machine compiles Rust at a time. The turn ends before the tests run. The wait for the turn and the wait for a clone are steps of their own in the gate's times.
- By hand, `scripts/landing-tests.sh` still builds in your worktree.

A second commit stops the gate from testing `attnd` for each change of a prompt. `attnd` only printed the folder's name.
