The Rust daemon, which no release runs yet, now knows at every moment whether a session is starting, running, hidden, waiting to be brought back, or closing. Before, it kept only a set of sessions being closed, so steps that met each other could both act on the same session.

What works differently in that daemon:

- Closing a session that is still starting stops the start, waits for it to end, and removes the session. No closed session is recorded for something that never ran.
- Two closes of one session end it once. The second waits for the first.
- When bringing back a stopped session fails, the session can be tried again. Before, a failure at the wrong moment could leave it refused until the daemon restarted.
- Starting a session that is already open is refused before anything is stored.

Each session has one phase, and only these changes are allowed. The two to look at are the ways out of "starting": it becomes running, or it can be brought back, or a close takes it.

```mermaid
stateDiagram-v2
    [*] --> Launching: start
    Launching --> Live: terminal runs
    Launching --> Recoverable: bringing it back failed
    Launching --> Closing: closed while starting
    Live --> Hidden: no pane shows it
    Hidden --> Live: shown again
    Live --> Recoverable: terminal lost
    Hidden --> Recoverable: terminal lost
    Recoverable --> Launching: brought back
    Live --> Closing: close
    Hidden --> Closing: close
    Recoverable --> Closing: close
    Closing --> Closed
    Closed --> [*]
```

A start, a close and the recovery after a restart each take a lease on the session first, so they run one after another. A close is the exception: before it asks for the lease it tells a running start to stop, because otherwise it would wait for the start to finish on its own.

The lease and the phases are the same as in the Go daemon, which is the one people use. This daemon still starts shells only. Agents come next and use the same phases.
