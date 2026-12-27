# Go back in a chat right after switching its agent

You switch a chat back to Claude, the screen shows Claude, and you go back to an earlier message or bring turns back at once. For a moment attn refused with "the chat is switching to another agent: try again once it has". It now waits that moment out and does what you asked. A switch that still waits for a run to end refuses as before.

```mermaid
sequenceDiagram
  participant App
  participant Daemon
  participant Chat log
  Daemon->>App: the chat runs on Claude
  App->>Daemon: bring turns back
  Note over Daemon: before: refused here<br/>now: waits for the switch
  Daemon->>Chat log: Claude takes the chat
  Daemon->>Chat log: turns come back
  Daemon->>App: done
```

This was the failure of `TestTurnsComeBackWithTheirCodexSessionAfterTheChatPassedThroughCodexUnused` in CI run 52124731436. On a loaded Linux machine that test failed 4 of 160 runs before and none of 160 after. A new test holds the switch open at that moment and asks for both.
