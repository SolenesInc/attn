Nothing changes in the product. Five tests of going back in a chat no longer fail by chance on a busy machine.

Each test kills attn's daemon while a chat goes back to an earlier message, starts the daemon again, and checks that the agent answers the new words exactly once. Two of them failed on `main` on 28 December, because the answer seemed to be missing. The answer did arrive. The test had looked too early.

A restarted daemon takes the chat's run up again in the background. An app that connects before the run reports itself is still shown the chat as idle, from before the crash. The tests took that for "the run is over".

```mermaid
sequenceDiagram
    participant T as Test's app
    participant D as Restarted daemon
    participant A as Agent
    T->>D: connects
    D-->>T: chat is idle (from before the crash)
    D->>A: takes the run up again
    D-->>T: chat works
    A-->>D: answer
    D-->>T: the answer's row, then the chat rests
    Note over T: the tests now wait for this
```

The tests now wait until the chat's own screen shows the answer and the chat rests. In use, an app that connects in that short moment shows the chat as idle until the run reports itself.
