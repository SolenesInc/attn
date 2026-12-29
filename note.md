# A chat no longer stops with "database is locked"

A chat could stop with "database is locked" when something else touched its session file at the wrong moment. Now the commit waits for its turn, which takes milliseconds.

Each chat keeps its session in its own SQLite file. The daemon commits to it on one thread, and a second connection moves the file's log into the file (a checkpoint) while the chat goes on. SQLite lets others read beside a writer, but a connection that catches the log's index half written takes the write lock for a moment to read it again.

A commit used to begin as a read and ask for the write lock at its first write. SQLite does not let such a transaction wait: it fails at once if the lock is taken. A commit now asks for the lock when it begins, where SQLite waits up to 5 seconds.

```mermaid
sequenceDiagram
    participant C as Chat's commit
    participant L as Write lock
    participant O as Checkpoint or reader
    O->>L: takes it for a moment
    Note over C,L: Before
    C->>L: reads, then asks at its first write
    L-->>C: "database is locked", the chat stops
    Note over C,L: Now
    C->>L: asks as it begins, and waits
    O->>L: gives it back
    L-->>C: the commit goes on
```

Opening a session asks for the same lock, so an open can also wait for a moment.
