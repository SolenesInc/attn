attn's supervisor no longer writes to a bot about a worker's question that the bot already has.

A bot can hand work to a worker, which is an agent of its own. When the worker has a question, the bot gets it first. The bot answers it, or passes it to you as a card. Meanwhile the worker rests.

The supervisor looks after agents that rest, and it did not know that somebody already had the question. After a while it told the bot that its worker needs the user. The bot spent a turn on a notice with nothing new in it, in some cases while you were already looking at the card.

Now an open question counts as something that will wake the worker, because the answer does:

```mermaid
flowchart TD
  R["An agent rests with an open question"] --> W{"Is it a bot's worker?"}
  W -->|no| T["Its turn opens to you, as before"]
  W -->|yes| Q["It rests. The bot or you have the question"]
  Q --> A["The answer wakes the worker"]
```

A worker also stays open while its question is open, even when its work is done. attn closes a finished worker by itself, and the answer would then find nobody.

The supervisor still tells the bot when a worker fails, waits on something that is stuck, or stops with nothing left to wake it.
