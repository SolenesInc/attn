A change in attn and the news of that change are now saved together. If the daemon stops at the wrong moment, either both are there after the restart or neither is.

attn's daemon tells the app, and its own background work, what changed by adding a *fact* to a log in its database: "this automation run failed", "this worktree was removed". Some places saved the change first and the fact a moment later. A daemon that stopped in between came back with the change and without the fact, so nothing that waits for the fact ever ran.

```mermaid
sequenceDiagram
    participant D as Daemon
    participant S as Database
    participant A as App and handlers
    rect rgb(245, 225, 225)
    Note over D,A: Before
    D->>S: save the change
    Note over D: a stop here loses the fact
    D->>S: save the fact
    S->>A: tell
    end
    rect rgb(225, 240, 225)
    Note over D,A: Now
    D->>S: save the change and the fact in one transaction
    D->>A: announce what was saved
    end
```

This covers automation runs, updates, pull requests, kept conversations, delegation roles, the inbox, activity lines, the context cap and sessions that take over a terminal. Worktrees are the exception: their rows are in a second database, so the fact is written right after the row and not in the same transaction.

One thing follows: when a save fails, attn no longer tells the app that it happened.

A new separate save is refused before it lands. Rust's linter, Clippy, rejects the daemon's publish functions and names the right call:

```
error: use of a disallowed method `attnd::daemon::Daemon::publish_fact`
   --> attnd/src/sessions/session_context_cap.rs:120:14
    = note: a fact that follows a store write goes into that write ...
```

79 places still publish on their own, and each states why in the code. Most tell of something that is not in the database, such as a connection or the size of a terminal. The others must wait until something else is true, such as a session being live.
