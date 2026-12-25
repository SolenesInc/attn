A test of bots on Codex no longer hangs CI on `main` for 20 minutes. Nothing changes for people who use attn.

The test checks what happens when someone changes the `bot_chat_shows` setting while a bot's agent is still opening its session. To create that moment, it makes a stand-in Codex wait at a gate when attn asks it for a new session, changes the setting, then opens the gate.

A new bot starts its agent at once, but the test put the gate up only after it had made the bot. Usually the gate still came first. When the agent was faster, it went past, and the test then waited forever to open a gate that nobody stood at.

```mermaid
sequenceDiagram
    participant T as Test
    participant A as Stand-in Codex
    Note over T,A: Before, when the agent was faster
    T->>A: make the bot (starts its agent)
    A->>A: opens its session, finds no gate
    T->>T: puts the gate up
    T--xA: opens the gate, nobody is there: hangs
    Note over T,A: Now
    T->>T: puts the gate up
    T->>A: make the bot (starts its agent)
    A->>A: waits at the gate
    T->>T: changes the setting
    T->>A: opens the gate, the agent goes on
```

The gate now goes up before the bot exists, so the setting always changes at the moment the test is about. The other test that holds a new session already did it in this order.
