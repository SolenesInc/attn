# The nightly Claude SDK check tests the port that attn ships, and no longer waits in line

attn talks to Claude Code through its own port of the Claude Agent SDK. Each night a job compares that port with the real SDK in 469 scenarios, on four versions of Claude Code. Until now it had two faults: it tested the old Go port, which no build of attn has carried since 25 December, and it took 132 minutes.

**Why it took so long.** 110 of the 132 minutes were a few scenarios that prove a time limit by sitting it out, for example "attn waits ten minutes for a session to go idle". Each waited alone, once per side and per CLI.

```mermaid
flowchart LR
  subgraph Before["Before: one after another, 132 min"]
    direction LR
    A1["scenarios"] --> A2["wait 10 min"] --> A3["wait 10 min"] --> A4["and so on"]
  end
  subgraph Now["Now: side by side"]
    direction TB
    B1["the waits, all at once"]
    B2["pinned CLI, then replay of the recordings"]
    B3["the three other CLIs"]
  end
```

| | Before | Now |
| --- | --- | --- |
| Port that is tested | Go, not shipped | Rust, shipped |
| Scenarios, CLIs, comparisons | 469 on four CLIs | the same |
| Time | 132 min (26 December) | about 13 min plus one build, computed from that night's step times |

**What to expect.** Most scenarios meet the Rust port live for the first time in the next nightly run. If it differs from the real SDK anywhere, that run turns red and names the scenario. That is a finding about the shipped port, which the Go port hid.

The check against real Claude accounts, started by hand, now builds the port in a job of its own. The job that may ask for Claude tokens runs no build script.
