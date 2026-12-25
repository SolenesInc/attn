A bot can now start under one of three rules for what its chat shows, set by `bot_chat_shows`: only its last text (`last`), only what it sends on purpose (`sent`), or every text (`all`). The default is `all`, and every chat looks as it did. This landing carries the value to the bot and records it. The chat's rows and the tool for sending will follow it in later landings.

A rule is only fair when the bot knew it. So the value belongs to the agent process that runs the bot, not to the moment you look at the chat. When attn starts that agent, it reads the setting once and uses it for three things: the sentence in the bot's instructions, the address where the agent finds attn's tools, and the value that each finished run stores.

```mermaid
sequenceDiagram
  participant S as Setting
  participant C as Bot's chat
  participant A as Agent
  participant L as Chat log
  C->>S: read the value (all)
  C->>A: start with the sentence and tools address for all
  A->>L: run ends, stored with all
  S->>C: changed to last
  Note over C,A: waits while a run is open
  C->>A: start again, with the sentence and address for last
  A->>L: next run ends, stored with last
```

For example, a bot answers twice under `all`, and you then choose `last`. The idle agent restarts with the new sentence and keeps its conversation. The two old answers stay marked `all`, so they will not fold later because of a choice made after them.

The setting covers a bot's own chat. The chats of its routines' runs and other agents' chats carry no value and do not restart when it changes. A few agent programs cannot take up an earlier conversation. attn does not restart those, so their runs keep the old value until the agent next starts, even though they read the new sentence with your next message.

Each bot's agent restarts once after this update, because its tools address gains the value.
