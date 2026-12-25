# The Rust daemon syncs the Notebook

The Rust daemon is being built next to attn's Go daemon, feature by feature. The normal app, its packages and every
release carry the Go daemon as before, and it calls none of this code, so nobody's attn changes with this landing.

```mermaid
flowchart LR
  subgraph home[Home]
    daemon[Rust daemon] -->|asks, answers| engine[attn-notebook-sync: today's Go engine as a program]
    engine --> folder[Notebook folder]
  end
  daemon <-->|bridge| outpost[Outpost and its Notebook folder]
```

**The Notebook syncs between a home and its outposts** from the Rust daemon. The engine stays the Go one: the daemon runs
it as a program of its own, so both daemons merge a note the same way. Tests kill the daemon in the middle of a sync, and
hand a folder to the Rust daemon and back.

**Outposts are complete.** A phone shows the screen of an outpost's terminal, and what an outpost's agent asks is answered
for its own machine: beds, folders and session names.

**Scripts no longer leak.** The daemon collects the cycles that a script's objects leave behind.

**A second app to try it in.** `make rust-app` builds an app of its own, "attn rust", with its own data that starts empty.
That build can open no other instance's data: the compiler refuses to build it for the normal attn, and
`scripts/check-attnd-is-go.sh` refuses to pack it anywhere else.

**The load of each machine** in the last hour is recorded and shown, as the Go daemon does since this week. With it, no
command of the machines' feature is missing.

**Every program starts faster on Linux.** The Rust daemon is linked without PIE, like the Go one: a start through it takes
about 2 ms of CPU instead of 5.5.

**About 180 more tests of the Go daemon now judge the Rust one too**, most of them of a home with its outposts.
