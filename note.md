Two tests of bots that write to each other no longer fail at random. Nothing changes in attn itself.

When a bot cannot start, the message waiting for it carries the reason as an error. The error goes away once the bot starts and reads the message. The tests looked for that too early: they waited for the daemon to go quiet, but the daemon is also quiet while the bot's last answer is still on its way to it. On a busy machine the tests then saw an error that was about to be removed.

```mermaid
sequenceDiagram
    participant T as Test
    participant A as Stand-in agent
    participant D as Daemon
    T->>A: end the reading turn
    Note over T,D: the old test checked here
    A->>D: empty answer
    D->>D: mark the message read, clear the error
    D->>T: bots_updated
    Note over T,D: the new test checks here
```

The tests now wait for the update that the daemon sends to every app when the message changes, and check the error then. If the error never clears, the wait fails the test.

Both tests moved from Go to Rust, where new daemon tests are written. For that, the Rust test world can now hold a chat turn open until the test answers it.
