You can now reload a session on an outpost right after you start it. Until now, a reload in the first moment either showed "session … already exists" or, worse, said that it worked and restarted nothing.

The home does not see an outpost's terminals itself. It judges whether one runs from the last report that the outpost sent. A session that had just started had no report yet, so the home took it for one that does not run, and a reload tried to start it instead of restarting it. If the first report came in halfway, the home noticed that the session "runs already" and stopped there, content.

```mermaid
sequenceDiagram
  participant App
  participant Home
  participant Outpost
  App->>Home: Start a shell on the outpost
  Home->>Outpost: Start it
  Outpost-->>Home: Started
  App->>Home: Reload it
  Note over Home: Before: no report yet, so it does not run.<br/>Now: the outpost confirmed the start, so it runs
  Home->>Outpost: Restart it
  Outpost-->>Home: First report
```

The home now remembers which report it had when it asked for the start. Until a newer one arrives, the confirmed start counts. After that the reports decide again, so a shell that exits at once still shows as ended. Everything else that asks whether such a session runs, like closing it or waiting for it, gets the same answer.

The fault is old. It stopped the first attempt to publish v0.19.0, where a test hit the gap by chance. That test now holds the report back every time.

One gap stays: if you start an ended session again and its outpost reboots in the instant between confirming the start and sending the first report, the session can show as running until the home restarts.
