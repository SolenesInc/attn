When you change how loud a session is on your phones, or where its delegations go, attn now records that change as an event, in the same database write. Before, the daemon saved the change and then told the apps directly, so nothing else in attn could follow it, and a crash between the two steps left no trace of the change.

There are two new events, each about one session: `session.push_bell.changed` and `session.routing.changed`. The apps get the same message as before, now sent from the event:

```mermaid
sequenceDiagram
    participant App
    participant Daemon
    participant Database
    App->>Daemon: route this session's delegations here
    Daemon->>Database: the routing and session.routing.changed, in one write
    Database-->>Daemon: the event
    Daemon->>App: session_state_changed for the session
    Daemon->>App: session_state_changed for each session delegated below it
```

A bell set on one phone only records no event, because it never concerned the other apps. One thing is fresher than before: a card that is open on a phone shows the new bell or routing at once, instead of after the session's next event.

The second change is about database upgrades. When a new version of attn upgrades its database, it writes down what it did: where the backup is, and anything it had to leave behind. A daemon in the background threw those lines away. They are now in `daemon.log`:

```text
[store] pre-migration backup written to …/backups/attn-premigration-….db (schema v… -> v…)
[store] migrated legacy …/attn.db into …/home.db + …/machine.db (backup: …)
```

`attn db restore`, which can upgrade an old backup, still prints them in the terminal.
