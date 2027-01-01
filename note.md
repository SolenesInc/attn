Nothing looks different yet. This is the first of four parts of **Queue v2**, a queue that shows each agent once, for as long as it needs you, with its asks inside its tile. It sits behind `queue_v2_enabled`, which is off and enters the Settings window with the next part.

Today two lists tell you what waits: the agents that owe you a turn, and the asks. An agent that asks something and works on is only in the second one. An agent that asked and then stopped is in both. Your last answer settles it, even when it also stopped to tell you something you haven't read.

With the setting on, attn's daemon works out one answer for each agent and sends it with the agent's session, as `needs_you`:

- **since**: when the wait began, from its stop or its oldest open ask, whichever came first.
- **asks**: the open asks whose answer this agent takes.

Your answer then only answers. Whether the agent leaves the queue depends on whether it owes you a turn:

```mermaid
stateDiagram-v2
  direction LR
  state "Working, with an ask" as W
  state "Stopped, with an ask" as S
  state "Stopped, ask answered" as T
  state "Needs nothing" as N
  W --> N: you answer
  S --> T: you answer
  T --> N: you settle it
```

An example. Conversation search asks two things and then stops with a summary. You answer both asks. Before, the second answer settled the agent, and the summary went by unseen. With the setting on, the agent stays until you press Settle. The price is that extra press after each answer to a stopped agent.

A snoozed agent needs nothing from you until it wakes, so its asks leave the queue with it. An ask with no agent left to take the answer belongs to no agent here. The app will show it as a row of its own.

No app reads any of this yet. The lists come next, then the tile, then the phone.
