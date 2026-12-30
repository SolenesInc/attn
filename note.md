One test of remote terminals no longer fails by chance on a busy machine. attn itself behaves as before.

The test resizes a terminal on an outpost from the app, then runs `stty size` there through the command line. These are two clients of the home, and attn keeps the order of commands within one client, not between two. So the command could reach the outpost before the resize:

```mermaid
sequenceDiagram
    participant App
    participant CLI
    participant Home
    participant Outpost
    App->>Home: resize to 93x31
    CLI->>Home: run "stty size"
    Home->>Outpost: run "stty size", as a call of its own
    Outpost-->>CLI: 24 80, the old size
    Home->>Outpost: resize, on the channel for typing
    Outpost-->>App: the terminal is now 93x31
```

The resize is late by a moment, never lost: the terminal takes the new size, and a running program is told of it as usual. Keys that you type after you resize a tile still arrive after the resize, because both come from the app.

The test now runs the command only after the app hears that the terminal has its new size, and still expects `31 93`.
