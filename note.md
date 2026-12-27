# Codex chats make room in the background

A long Codex chat no longer stops to make room. When a chat grows, Codex has to compact it: it replaces the older part of the conversation with a summary. Codex now starts on that summary while there is still room left, and goes on working meanwhile.

This was an experimental setting, off by default. Now every Codex chat works this way, and the setting is gone from Settings → Experimental.

Take a chat on a model with a window of 272,000 tokens:

| | Before | Now |
|---|---|---|
| Compaction starts at | 244,800 tokens (90%) | 231,200 tokens (85%) |
| While Codex writes the summary | the chat waits | the chat goes on |
| The mark on the context meter | 244,800 | 231,200 |

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Codex
    attn->>Codex: start the chat, compact in the background at 85%
    You->>Codex: a message takes the chat past 231,200 tokens
    par
        Codex->>Codex: write the summary
    and
        Codex->>You: go on with the answer
    end
    Codex->>Codex: continue from the summary
```

attn only tells Codex when to start. Codex writes the summary, and it still calls this way of compacting unfinished, so a later version of Codex can change it. attn installs the version of Codex that its chats run, and that version still knows both of the values attn sends.

Codex chats that are already open get this when their agent starts next. Codex in a terminal is not affected, and neither are other agents.
