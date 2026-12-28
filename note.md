A bot's finished worker now closes 15 minutes after the bot read its result, even when the bot never rests.

Before, attn looked at a finished worker again only when its bot had rested for 15 minutes. A bot that gets a message every few minutes never rests that long, so all its finished workers stayed open.

```mermaid
flowchart LR
  A[Worker's seed is done] --> B{Has the bot read the result?}
  B -- no --> C[Stays open]
  C -- bot reads its inbox --> D
  B -- yes --> D{15 min since the read and since the worker's last stop?}
  D -- no --> E[Stays open, one timer per bot]
  E -- timer --> D
  D -- yes --> F[Closes; a message from the bot opens it again]
```

**Example.** A bot gets and reads a message every ten minutes. Its worker finishes, and the bot reads the result at 10:00. The worker is still open at 10:10 and closes at 10:15. Before, it stayed open until the bot had a quiet quarter of an hour.

**What keeps a worker open.** A worker that works, waits on an answer to its question, or has mail that it did not read stays open.

**After a restart** the 15 minutes still hold, because attn takes the time from the read mark in the inbox.

**What does not change.** This is only for the workers of a bot, in a terminal or in a chat. Other delegates close as before.
