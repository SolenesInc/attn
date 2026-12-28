# A routine hears when you close its worker

When you close an agent that a bot's routine started, before its work is done,
the routine's own chat now hears of it. Before, the note went to the bot's
chat with you, which had not started that work and knew nothing of it.

The routine can then tell the bot what stays undone, as it does with every
other result. When the routine's chat is closed already, the bot's chat gets
the note.

```mermaid
flowchart LR
  U[You close the worker] --> R[Routine's chat]
  R -->|only what matters to you| B[Bot's chat]
```
