# A video shows the file its screen names now

A module's screen can show one file and then another in the same place. When the second came before attn had an answer for the first, the late answer still landed there: the first file's picture, or its error, stood where the second belonged, and stayed.

A video now remembers which request it waits for, and takes only that answer.

```mermaid
sequenceDiagram
  participant Screen as Module's screen
  participant Video as Video in that place
  participant Daemon
  Screen->>Video: show A
  Video->>Daemon: open A (request 1)
  Screen->>Video: show B instead
  Video->>Daemon: open B (request 2)
  Daemon-->>Video: answer 1
  Note over Video: before: A replaces B<br/>now: ignored, it waits for 2
  Daemon-->>Video: answer 2
  Note over Video: B shows
```

The same holds after a switch to another profile and back. A video whose tile moves to another desktop while it loads now gets its answer there too. That answer went to the old place before, where no video was left to take it.
