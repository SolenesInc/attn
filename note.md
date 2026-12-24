# The Rust daemon has the whole session monitor

The session monitor decides what attn shows for a session: working, waiting or idle, why, its title, its cost, and whose turn it is. It also types attn's messages into an agent's terminal, one at a time and never over the user. All of it now exists in Rust beside the Go one. The attn you run still uses the Go daemon, and no release holds the Rust one.

```mermaid
flowchart LR
  subgraph evidence[What a session gives]
    T[terminal activity]
    H[hook and driver reports]
    F[the transcript file]
    C[steps of the clock]
  end
  evidence --> M[session monitor]
  M --> S[state and reason]
  M --> N[title]
  M --> K[cost]
  M --> U[turn and countdown]
  M --> P[text typed into the terminal]
```

## How we know that it answers the same

Go's end-to-end tests were recorded: every report that reached a monitor, with the steps of its clock. Both languages then answer the same recording, and the answers are compared in order.

```mermaid
flowchart LR
  W[Go tests that drive real sessions] -->|524 daemons recorded| R[recording]
  R --> G[Go monitor]
  R --> X[Rust monitor]
  G --> A{same answers?}
  X --> A
```

One recorded case: an agent finishes its reply, 30 seconds pass with no key pressed, and a 15-second countdown to close the turn starts. Both monitors print the same state, the same reason and a countdown that ends 15 seconds later. 64 scripts stay in the repository, so a later change to one side alone fails a test.

## An idle session costs little

A monitor looks at its agent's transcript twice a second. The first Rust version started a thread for each look. Now all monitors look at the same moment, on one thread.

50 idle sessions for one minute, on Linux:

| | Rust before | Rust now | Go |
|---|---|---|---|
| Wakeups, sessions started together | 15,339 | 1,397 to 1,569 | 1,022 to 1,859 |
| Wakeups, sessions started 10 ms apart | 18,788 | 1,439 to 1,569 | 36,760 to 39,731 |
| CPU time, started together | 1.39 s | 0.13 to 0.14 s | 0.06 to 0.08 s |

Rust still uses more CPU than Go when all sessions start together, about 0.2 % of one core.

## Not run on a Mac yet

GitHub had no Mac runner for the check before this landing. The Mac run of the landed commit follows, and its result goes on the seed `convert-session-monitor`.

## What the Rust daemon does with it today

It runs shells only, so it uses the part that tells a busy shell from one at its prompt, and it now also says why. Agents come with the conversion of the daemon itself. The few answers that differ from Go's are in `rust/attn-session-monitor/LEFT_OUT.md`.
