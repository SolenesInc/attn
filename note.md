The context bar of a Claude Code chat now marks the point where Claude Code will really compact the chat, on the computer and on the phone.

Before, attn worked the point out itself: the size of the window less 33,000 tokens, so 967,000 of 1,000,000. That is no longer true for every account. Claude Code can receive a smaller compaction window for a model from Anthropic's servers. For Opus 5.6 on such an account it compacts at about 367,000. Chats compacted while the bar said there was plenty of room.

Below, a chat has used 196k. The thin line is the mark, a little over a third of the way along the bar. It used to stand at the far right end.

![The context bar of a chat at 196k of 1m, with the mark at 37%](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6c33fd5efd67e138c2f21ad95cea99ae3e84c53dafc4bc6eaf55f4162142faad.png)

The same chat then grew to 372k, and Claude Code compacted it by itself:

![The chat after the compaction, with the line "Compacted when full, 372k to 3k tokens"](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6a3a8447c27fcfd1d0556fcbf014204b5d3c729d3afe1d5b87c3e267c6edea45.png)

Claude Code answers a question about its context, but it only knows the point once the model has replied to the running process. Asked earlier, it says 967,000 even on an account where it then compacts at 367,000. So attn asks after each run that the model answered, and keeps the answer with the chat, where it survives a restart.

```mermaid
sequenceDiagram
    participant C as Claude Code
    participant A as attn daemon
    participant S as Computer and phone
    C->>A: the run ended, 196k used of 1m
    A->>S: used and window
    A->>C: get_context_usage
    C->>A: compacts at 367,000
    A->>S: the mark, at 367,000
```

- A chat shows no mark until Claude Code has said its point, which is a moment after its first reply.
- The number of used tokens still changes only when a run ends or the chat compacts. In one long run the bar can stand still while the context fills up.
- Chats of other agents keep the marks they had.
