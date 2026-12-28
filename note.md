# A routine's worker belongs to the routine's bot

A routine of a bot runs in a chat of its own, in the background. When that chat started another agent, attn did not see that the agent worked for a bot: it looked only for the bot's own chat above it. So the agent got a tile and a place in the user's list, like one the user had started.

Now it is the bot's worker, as one that the bot started itself. It has no tile, its first message says which bot it works for, and it closes when the bot is removed.

What it brings goes to the routine's chat, which started it:

```mermaid
flowchart LR
  routine["Routine's chat"] -- starts --> worker["Worker"]
  worker -- "result, failure, message" --> routine
  supervisor["Attention supervisor"] -- "it stopped without finishing" --> routine
  routine -- "routine_report, only when there is something to tell" --> bot["Bot's chat"]
```

Example: the routine "Rent check" has a worker read the bank statement. The worker finishes, attn wakes the routine's chat with the result, and the routine reports "The rent went out twice". The bot's chat gets that one report and nothing else of the worker.

Two things are not in this landing. A question of such a worker still goes to the bot's own chat first; the routine's chat takes it over next. And a routine's text does not yet tell it to start workers.

attn asks which chats belong to routines each time it works out whose worker an agent is. With 20 routines and 4,000 runs that read takes 0.6 ms.
