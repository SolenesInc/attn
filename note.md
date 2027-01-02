# An agent hears why its program was killed, and terminals that agents open have a limit

With memory limits for agents turned on, Linux ends a program when its agent uses too much memory. Until now the agent saw only "Killed". It now gets a message in its inbox that names the program, its size and the limit it met. The limits are experimental and off by default, and need Linux.

```mermaid
flowchart LR
  K[Linux ends a program] --> M[attn on that machine notices]
  M --> Q[10 quiet seconds, at most 60]
  Q --> H[The home sends the agent one message]
  H --> A{Does the work fit in less?}
  A -->|yes| R[The agent runs it with fewer jobs]
  A -->|no| U[The agent asks you for an amount]
  U -->|you agree| E[attn session memory]
```

A build often loses several programs one after the other. attn waits until none has ended for ten seconds, so the agent reads one message and not twenty. Agents that share one Codex or OpenCode server share its limit, so each agent that was working on that server gets the message.

The Machines tile shows the limit under each agent's memory. The bar is the whole machine, the filled part is what the agent uses, and the tick is its limit. The bar turns orange from 90% of the limit on. `attn machine ps` shows the same as `44 GB of 48 GB`.

![An agent near its limit, and one with a limit of its own](https://land-feed.caketroll.cloud/m/SolenesInc/attn/453be28baf5e39a8881296a68c2658b64eb8f1d2b80990835c7552c436d4ad05.png)

When one agent's work needs more, you can give it a limit of its own with `attn session memory <session> 60GB`. It holds until that agent closes, through reloads and restarts, and never goes above the limit of all agents together. An outpost that is away applies it once it reconnects.

A terminal that an agent opens with `attn terminal open` now has a limit of its own too, the same size as an agent's. It keeps that limit after the agent closes. When Linux ends a program there, the agent that opened the terminal gets the message. A terminal that you open has no limit, even when an agent types into it.

attn tells an agent to ask you before it raises its own limit, but does not check that you agreed. Taking a limit back can end a program that already uses more. A build in Docker runs inside Docker's own service, so no agent's limit covers it.
