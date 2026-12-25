Nothing changes yet for people who use attn. This prepares the daemon that is being rewritten from Go to Rust, which no app or release contains.

When an app connects, the daemon sends it one large first message with everything on the screen: settings, desktops, sessions, seeds. After that it sends only changes. A change must never overtake the first message, because the app would then apply it to a screen that it does not have.

In the Go daemon, the garden (the list of seeds) guards against this itself: it holds back its changes to one app until that app's first message is in the queue. The Rust daemon had no place for such a guard, because a feature was only told which profile the app shows. Now a feature can get the connected app itself, and leave a step that runs when the message is queued.

```mermaid
sequenceDiagram
    participant App
    participant Daemon
    participant Garden
    App->>Daemon: connects
    Daemon->>Garden: your part of the first screen?
    Garden-->>Daemon: the seeds, and a step for later
    Note over Garden: a seed changes, and the change waits
    Daemon->>App: first screen (queued)
    Daemon->>Garden: runs the step
    Garden->>App: the change
```

If the message cannot be queued, because the app has gone, the step does not run. It is dropped, and dropping it lets go of whatever it held.

The garden itself uses this in the next landing.
