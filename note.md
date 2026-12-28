# A routine answers its own worker's questions first

A bot's routine can start another agent to do part of its work. When that
agent asked something, the question went to the bot's own chat, which had not
seen the work. Now it goes to the routine's chat, which has.

The routine answers it, or hands it on. The bot's own chat gets what the
routine hands on, with the name of the routine, and can answer too. You are
asked last, only when neither could.

```mermaid
flowchart LR
  W[Worker asks] --> R[Routine's chat]
  R -->|answers| W
  R -->|passes it, or its turn ends without an answer| B[Bot's chat]
  B -->|answers| W
  B -->|passes it, or its turn ends without an answer| U[You]
  U -->|answer| W
```

A question cannot get stuck on the way. When a chat's turn ends without an
answer, fails or is stopped, or when no agent can start for it, the question
moves on by itself. attn reads who holds it from the messages in the chats, so
a restart loses nothing.

A routine can act only on questions of agents that it started. The answer
carries the bot's name, as before.

Routines now also read their own short rules for when to start another agent.
Before, they read the rules written for other agents.
