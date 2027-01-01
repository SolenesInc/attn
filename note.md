An agent that reports to another agent no longer calls you as well. When one agent starts a second one, the second one's result goes to the first. Until now it also opened a turn in your queue, so you were called for work that another agent was already reading. Today this concerns only agents that Attnx starts on its shared server, which is off by default.

It still calls you when the run failed, when it needs an approval or asks you something, and when you wrote to it yourself. That last rule holds when the answer comes later: if you ask "does it build?" and the agent waits for a program in the background, its answer opens a turn.

```mermaid
flowchart TD
  E[A run of a started agent ends] --> F{Failed, or needs an approval?}
  F -- yes --> T[Opens a turn for you]
  F -- no --> A{Is the agent above still open?}
  A -- no --> T
  A -- yes --> P{Did a person write what this run answers?}
  P -- yes --> T
  P -- no --> Q[Quiet, the agent above has the result]
```

**One order for the queue.** This part shows only with the experimental Queue v2 on. Home now works out which agent comes next and sends the same order to the Mac app and the phone, so the two cannot disagree. It puts agents with priority first, and then finishes one family of agents before it goes to the next.

Say a lead started a tester and an importer, and an indexer runs by itself. They ask in the order tester, indexer, importer. Home's order is tester, importer, indexer: once you are with the tester, its sibling comes next, and then the indexer. An agent of the family that asks after you came does not push in.

```mermaid
sequenceDiagram
  participant A as Agents
  participant H as Home
  participant M as Mac app
  participant P as Phone
  A->>H: an ask opens
  H->>H: works out the order, with a higher revision
  H->>M: queue_order_updated
  H->>P: sessions, with queue_order
```

**The phone learns the chain.** Home now tells the phone which agent started which, with the names of closed agents in between. The phone can close one agent or open a closed one again, and the agents that it started stay open.

Neither app draws the order or the chain from this yet. That comes in the next landings for the Mac app and the phone.

Cost, on a release build with 31 agents on a busy machine: the order takes about 6 ms to work out for each change, only with Queue v2 on. Who started whom adds about 5 ms to a 26 ms update for a phone of the new version.
