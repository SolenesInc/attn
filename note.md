One of our daemon tests failed now and then on `main` for a reason that was not a bug in attn. It no longer does. Nothing changes for people who use attn.

The test sends a message to a chat that runs on an outpost, then opens files from it on a phone. It used to wait until the app showed the chat as working, and then as idle.

An outpost tells its home only the latest state of a chat, and sends the next one after the home has answered the last. The stand-in agent finishes a turn in about 15 ms. When the whole turn fits inside one of those answers, the home hears only that the chat is idle again:

```mermaid
sequenceDiagram
  participant O as Outpost
  participant H as Home
  participant T as Test
  O->>H: idle
  Note over O: the turn starts and ends
  H-->>O: answered
  O->>H: idle, newer
  H->>T: idle, newer
  Note over T: the old test still waited for "working"
```

The test now waits for an idle state newer than the one before its message, which the home always gets. The other tests that wait for "working" on an outpost hold their agent in the turn, so the state stays until the home has it.
