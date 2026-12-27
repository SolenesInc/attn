A fix in one feature of the daemon now compiles that feature and nothing else. The daemon was one Rust crate of 180,000 lines, so a changed line in the garden made the compiler go through asks, terminals and phones as well. It is now 23 crates: one for each of 19 features, and four that they share. What attn does stays the same.

| After a fix in one feature | Before | Now |
|---|---|---|
| Debug build | 21.4 s | 4.8 s |
| Release build | 99 s | 13.7 s |
| Debug build from nothing | 290 s | 149 s |
| Memory of the largest compiler process, from nothing | 8.6 GB | 3.3 GB |

Measured on a machine with 16 cores. The first two rows are the median of three.

The arrows show who may use whom. A feature never names another one, so a change in one cannot make another compile again:

```mermaid
flowchart TD
  program["the program: starts everything and connects the features"]
  program --> garden & asks & terminals & more["16 more features"]
  garden & asks & terminals & more --> api["api: what each feature offers to the others"]
  api --> base["base: what several features use"]
  base --> state["state: the Daemon and what it holds in memory"]
```

Features still need each other. When a seed closes, the garden rings the agents that wait for it, and ringing belongs to the agents feature. The garden finds that function in a list called an interface: `api` holds one for each feature, with the functions that others may call. At its start the program fills in who answers each call.

```mermaid
sequenceDiagram
  participant P as program
  participant G as garden
  participant A as api
  participant F as agents
  P->>A: at the start: agents answers these calls
  G->>A: ring this agent
  A->>F: the same call
```

If somebody adds a feature and forgets to connect it, the program does not compile, and the compiler names the feature.

Two rules keep it this way, and the check before each landing holds them: a feature may not declare another one, and the three shared crates have a largest size, because a change in one of them still compiles every feature. `rust/attnd/AGENTS.md` says how to call another feature and how to add one.

One thing gets worse for now. The daemon that a public release ships would grow from 116 to 163 MB, or from 46 to 67 MB to download, because each crate compiles the general code it uses for itself. Compiling the 23 crates for size brings that back to 125 and 49 MB without a slower daemon, and that follows as a change of its own before a release (seed s-yperr7).

A program made the split, so branches that were open today do not have to be redone by hand: one command moves such a branch onto the crates. It is attached to the seed s-k7f6f1.
