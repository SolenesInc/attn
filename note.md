# A bot that cannot start is tried once for a message, not again and again

When one bot writes to another, attn starts the reader's agent. Some agents start and then refuse to go on, for example a Claude Code that is older than attn needs. Until now attn started such an agent twice for one message, and once more for every later message. Each try left another failed start in that bot's chat.

Now the agent is started once. The bots' line keeps saying why it did not start, in the agent's own words. Later messages wait and do not start it again.

## Why it happened

A chat remembers that its agent refused to start, and then starts it for nobody but you. attn forgot this each time anything about the bot changed, and a message between two bots counted as such a change. So the message that had just failed cleared the way for its own second try.

```mermaid
flowchart LR
  M[Iris writes to Ledger] --> S[Ledger's agent starts]
  S --> R[It refuses, and the chat remembers]
  R --> C[attn notes the reason on the message]
  C -- before --> F[The chat forgets the refusal] --> S
  C -- now --> W[The chat waits]
```

## What ends the wait

You write to the bot, or press Retry: the agent starts at once.

After one of these, the next message may start it again:

- What the chat runs with changes: its program, its model or its instructions.
- You sign in to its agent's account in attn.
- A plugin's configuration changes.

A routine of the bot has a chat of its own, and each of its runs tries once, as before. The messages that waited are read once the bot's agent has started.
