Codex chats now show how much of your plan is left, with the same columns and card as Claude Code and OpenCode Go chats, on the computer and the phone.

Here 74% of the 5-hour limit is used, so its fill is yellow. It stands below the line, because at this pace the limit runs out before the reset.

![A Codex chat with the limits card open above the message field](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8304a9ce0f11f554249cc3743a6f44b1332611421e60dc38dd7aa6c638ef0a5c.png)

**How it gets there.** attn talks to Codex through `codex-acp`. Since version 2.17.0, which attn installs, it can say how much of the account's plan is used. attn asks once as a chat opens, at most every five minutes over all Codex chats. After that Codex reports each change itself.

```mermaid
sequenceDiagram
  participant Chat as Codex chat
  participant Daemon as attn daemon
  participant Codex as codex-acp
  Chat->>Daemon: opens
  Daemon->>Codex: quota/status
  Codex-->>Daemon: 5-hour 74%, weekly 31%
  Daemon-->>Chat: columns in every Codex chat
  Note over Codex: a turn uses the plan
  Codex->>Daemon: quota/status_update
  Daemon-->>Chat: columns move
```

**Boundaries**

- Only the plan's own limits show, not credits or a limit that belongs to one model.
- A limit shows when its period is 5 hours, a week or 30 days. attn has no approved name for another length, so it leaves such a limit out.
- With an API key there are no columns. An older `codex-acp` does not report limits, so its chats show none.
- The picture comes from the real app with a stand-in Codex. The answers' shape was read from the code of `codex-acp` 2.17.0, and no signed-in account has been tried yet.
