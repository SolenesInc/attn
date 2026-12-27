A chat on Attnx, attn's own coding agent, can now go back to an earlier message and bring the turns back, as a Claude Code chat can. The setting `chat_go_back_enabled` is still off by default, and it needs an attnx newer than 0.1.7, which has no release yet.

Going back means choosing an earlier message, changing its words and sending it again. The agent then has to forget what came after that message. Attnx does this inside the session file that the chat already has: one file can hold several conversations.

```mermaid
flowchart LR
  subgraph file [one session file]
    A[first] --> B[second] --> C[third]
    A -. "fork after the run that answered first" .-> D[another second]
  end
  chat([the chat]) == "goes on in" ==> D
  chat -. "Bring back opens it again" .-> C
```

The conversation before stays whole, so Bring back only opens it again by its number. For this, attn's chat log keeps two numbers at the end of each run: the conversation, and the position in it. A chat that moved between agents and session files so goes back into the right one.

**An attnx that is too old.** Version 0.1.7 opens the first conversation whatever attn asks for, and would answer from the wrong turns. The new one names the conversation that it opened. When that name is missing, attn ends attnx before it gives it any words, and says so in the chat:

> this attnx is too old for a chat that went back to an earlier message, so it needs an update

| Chat on | Messages that offer going back |
| --- | --- |
| attnx 0.1.7 | the first one only, which starts a new session |
| the next release | every message that started a run |

**What was tried.** A real attnx built from its main branch ran in a chat on a test instance, against a scripted model service, so no provider was asked. After going back, the model got "first words / another second" and nothing of the turns that left. This held after a daemon restart, and with a command still running in the background, which stopped and was reported once. Bring back returned each set of turns. The released 0.1.7 in its place got no words, and the chat went on once the new one was back. What a real provider reads from its cache is not measured yet.

Attnx's side is described in [its own landing](https://land-feed.caketroll.cloud/SolenesInc/attnx/95e4ce1).

**A test that failed by chance is fixed too.** The plays in `rust/attn-chats` correct each journal offset for the length of a process id. They did it with the newest agent's id, and after comparing. When Linux ran out of seven-digit ids during a run and began again with short ones, a play of an agent that had been restarted failed with a lone `journal_offset=…`. Builds on a busy machine use up all the ids in about an hour, so this stopped landings. Each journal now keeps its own correction.
