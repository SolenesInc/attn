The Rust daemon, which no app uses yet, gets its last corrections before it can replace the Go one. Building it also got much faster.

**A start that fails no longer blocks the next one.** Only one daemon may run per data folder, and a lock on its process file ensures that. A Rust daemon that could not start, for example because another program held its port, said so to `attn daemon ensure` while it still held the lock. A second `ensure` right after it started a daemon that found the lock taken, took the first one for a running daemon, and left. The command then waited for a daemon that did not exist, for up to a minute. The daemon now lets go of the lock before it reports the failure.

```mermaid
sequenceDiagram
  participant A as ensure 1
  participant D1 as daemon 1
  participant B as ensure 2
  participant D2 as daemon 2
  A->>D1: start
  Note over D1: the port is taken
  D1->>D1: let go of the lock (new)
  D1-->>A: could not start, and why
  B->>D2: start
  D2->>D2: take the lock
  D2-->>B: its own answer, at once
```

**Two conversations offered to a fresh session.** When an agent starts, attn watches for its conversation. If two were offered before the first was settled, both ended up on one monitor, and the session was left without its state, cost and title. The second one now gets a monitor of its own.

**A reloaded shell on an outpost.** A shell that had ended with an error kept its exit screen after a reload, so the session showed as idle while a command ran. The outpost now clears that screen when the new shell has started.

**A cut connection between a home and its outpost.** A new test cuts the connection at 35 places while someone types into a terminal of the outpost. The next connection must take the keys, and the shell must live on. It passes with both daemons, and with one of each.

**Building.** The Rust daemon carried its version and commit in its lowest layer, so every commit compiled all of it again. The version is now written into the finished file. All worktrees of a machine also share one build folder, and the compiler keeps what it did before.

| Release build of the Rust daemon, on Victor's Linux desktop | Before | Now |
| --- | --- | --- |
| Another commit, same Rust code | about 8 min | 1 s |
| One changed line in the daemon | 324 s | 63 to 84 s |

CI also stopped saving this repository's own compiled crates in its cache. That one entry was 6.2 GB of the 10 GB that GitHub allows.
