An agent that asks you something in the moment attn stops is now in your queue after the restart. Before, it could come back showing "waiting" while attn told nobody.

It took three things at once. You had started a new conversation in the agent's terminal, with `/clear` or a resume. attn had not yet given that conversation its own session, which on an outpost can take as long as its home is away. And attn stopped after it had read the agent's reply as a question, but before it had marked the agent as waiting.

attn saves such a conversation with what it did so far, including that reading of the last reply. After a restart it must tell two cases apart:

- The agent was already marked as waiting before the stop. You were told then, so a restart must not tell you again.
- The reading was saved, but the mark was not. Nobody was told yet.

The saved conversation did not say which case it was, and attn always assumed the first.

```mermaid
sequenceDiagram
    participant Agent
    participant Before as attn before the stop
    participant Saved as Saved conversation
    participant After as attn after the restart
    Agent->>Before: "With or without tax?"
    Before->>Before: reads it as a question
    Before->>Saved: saves the reading, "not applied yet"
    Note over Before: stops here
    Saved->>After: the reading, "not applied yet"
    After->>After: marks the agent as waiting
    After->>After: opens your turn
```

Now the saved conversation also says whether the last reading still waits to be applied. If it does, attn opens your turn when it marks the agent as waiting. If it does not, attn opens none, as before. A conversation that an older attn saved counts as already applied.

A session that stays in one conversation never had this fault. attn saves nothing for it until the mark is made, so after a restart it reads the reply again.
