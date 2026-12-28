A chat now reports what its runs cost once for each start of its agent, and right away when the agent's program ends with the run.

attn counts the cost of a chat from its log. Until now the report went out whenever something loaded the end of that log. A mere question, such as "is this chat working?", did so too.

```mermaid
sequenceDiagram
  participant R as attn after a restart
  participant L as the agent's loop
  participant C as cost of the chat
  R->>L: take up the old agent
  L->>C: usage
  R->>R: "is it working?"
  R-->>C: usage again (before this change)
```

Whether the second report came depended on which of the two was faster. That made a recorded test fail now and then on main.

**What works differently**

- A question reports nothing. The loop of the agent reports when it begins. After a restart with no agent to take up, the recovery reports instead.
- When the last line of a run and the end of the program arrive together, the run is counted at once. Before, it was missing until the next message, question or restart.

**Example.** An attnx agent answers and its program ends in the same moment. The chat's cost includes that answer immediately. Before, it could stay out until you wrote again.

The totals are the same as before, because a report replaces the last one. The recorded plays changed in usage reports only: 272 repeats are gone and 69 reports come earlier or for the first time.
