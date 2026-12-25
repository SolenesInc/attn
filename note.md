# A bot's open chat follows "What shows as a bot's messages" at once

Change what shows as a bot's messages (last, sent or all) while the bot is idle, and its open chat now names the new value right away. Before, the chat kept the old value until you sent the next message.

When the setting changes, attn ends the bot's idle agent, because an agent keeps the value it started with. It starts no new one until there is a message to read. The chat still described the ended agent. Now it describes an agent only while that agent runs, and otherwise names the value the next one will start with.

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Agent as Bot's idle agent (all)
    participant Chat as Open chat
    You->>attn: set to "last"
    attn->>Agent: end
    Agent-->>attn: ended
    Note over Chat: before: still "all" until the next message
    attn->>Chat: now: "last"
```

An agent that attn cannot restart, because it cannot take its session up again, keeps running with its old value, and the chat keeps saying so. Messages of runs that are over stay as they were. The Go and Rust daemons behave the same.

This also ends an occasional red run on main: a test changed the setting while the bot's agent was starting, and passed only when the change came first.
