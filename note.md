# Idle Claude chats compact by one switch

attn now summarizes a long Claude chat while it sits idle, on every home where chats are on. Before, this happened only for people who had turned on an experimental setting, and they then chose between three moments for it.

The switch is **Autocompact idle Claude chats** in Settings → Chat, and it starts on.

![The Chat page of Settings, with the switch on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5df310a883da9792f0489a78d2552bd99561712ccedb7084634c75c7c042a8d6.png)

Before, the choice stood in Settings → Background agents, behind the experimental setting:

![The old row with three choices](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d9896537bbf529e1d76a293ec524df840dffb812988e178a7430eaaf4ad48ddd.png)

## Why

Claude keeps a ready copy of a conversation, its prompt cache, for one hour or five minutes after its last answer. While the copy is there, reading a long conversation costs little. Once it is gone, the next message sends the whole conversation again. So attn asks Claude to summarize the chat 2 minutes before the copy expires. The next message then goes out with the short summary.

## One real case

A Claude chat holds 250,000 tokens, and its copy lasts one hour. You stop writing at 10:00. At 10:58 attn sends `/compact`. You write again at noon, and Claude answers from the summary. You still see every earlier message.

```mermaid
stateDiagram-v2
    [*] --> Idle: Claude ends its answer
    Idle --> Compacting: 2 minutes before the cache expires, 200,000 tokens or more, switch on
    Compacting --> Idle: summary ready
    Idle --> Working: you send a message
    Working --> Idle: Claude ends its answer
```

## Boundaries

- A message never starts a compaction now. Before, a message sent after the copy had expired could wait for one first. A message sent while a compaction already runs still waits for it.
- attn leaves a chat alone while a message, an approval or a background task waits in it.
- The summary can lose detail, and Claude works from it afterwards. Turn the switch off to keep idle chats whole. Claude still compacts a chat that is full.
- The update deletes the old choice, also "Never", so every home starts with the switch on.
- Chats themselves are still experimental. A home without **Chat agents** sees no change.
