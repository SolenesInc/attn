# The app shows why a session is working, even when that changes during a session's first moments

attn shows a reason beside a session's state: the session is working because its program says so, because a turn is open, and so on. With the Rust daemon, the app could keep an old reason until the session's next update. The state itself was always right. The countdown that settles a turn by itself could be lost in the same way.

It happened while the daemon was still settling which conversation a session is in, right after the first prompt. During that time the daemon saves each change, but waits to apply it.

```mermaid
sequenceDiagram
  participant A as Agent
  participant D as Daemon
  participant P as App
  Note over D: settling the conversation, changes wait
  A->>D: prompt taken
  D->>P: working, a turn is open
  A->>D: the program says it is working
  Note over D: before: saved without an event
  Note over D: now: saved with its own event
  Note over D: settled, the latest change is applied
  Note over D: before: skips the event, one of that name went out earlier
  D->>P: now: working, the program says so
```

The daemon decided whether to store an event by looking at the session's saved row, and the reason is not in that row. It now stores an event for every change that the app shows. "One of that name went out earlier" is then a safe reason to skip.

A change of reason still makes one event, as before. It also rewrites the session's row in the same database transaction. An idle session writes nothing: an hour of idle time added no event and no row.

The Go daemon has the same fault. It stays, because that daemon is about to be removed.
