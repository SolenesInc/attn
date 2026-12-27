A landing whose Go tests check attn's modules no longer compiles the module checker from nothing. The gate, which every landing passes before it reaches `main`, now builds that program in a copy of the repository that the machine keeps between landings, so only what changed compiles.

The Go tests start two programs of the native app: the module checker (`attn-module-check`) and, in one test, the app itself (`attn-app`). Each machine stores finished programs under a key made from all their source files. A landing that changes the app makes a new key, so the next gate that needs the checker has to build it. It did that in the landing's own worktree, where nothing was compiled yet.

```mermaid
flowchart LR
  T[Selected Go tests need the checker] --> S{Stored on this machine?}
  S -->|yes| G[Go tests start]
  S -->|no, before| W[Worktree: compile everything] --> G
  S -->|no, now| K[Kept copy: compile what changed] --> G
```

| The checker is not stored | Seconds | Crates compiled |
|---|---|---|
| Nothing compiled yet | 270 | 112 |
| Kept copy, after a change to one colour scheme | 5 | 2 |

Both were measured on ai-sandbox with one build each. In the gate that prompted this, 268 of 471 seconds went into that build. How long a real gate takes now depends on how much of the app changed since the copy was last used.

The build runs beside the daemon's when the machine has memory for both. The Go tests wait until the programs are stored, so they never start one of another commit. A gate that finds them stored does not touch the kept copy.

One gap closes with it: when a landing had no Rust tests to run, the gate did not look at the result of its background jobs. It now does, so a failed build stops the landing.
