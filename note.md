When the Rust store closes, home.db by itself now holds everything that was written. Before, the last writes could stay in the file beside it, home.db-wal, so a copy of home.db alone lacked them. Nothing changes for a user yet: the running daemon still keeps its data with Go, and nothing uses this store until the Rust daemon does.

A review of the store's core, by a reader on another vendor's model, found this and two smaller ways in which it was not like Go's:

- **Closing.** SQLite moves the last writes into the database when its last connection closes. The Rust store has many threads that each close their own connection, and when they do so at the same moment each can take another for the last. The store now moves the writes itself, once every connection is gone, for the home, the machine and the copies from another home. It says so when a file could not take them.
- **Copying the home.** A copy of the whole home for a backup or a move ran where closing did not see it. Closing now waits for a copy that runs and refuses one that comes later. A copy also no longer makes an empty home.db when the real one was moved away.
- **Reading without waiting.** Some reads do not wait for a write that is running. They now reach only the home's own data. The copies from another home change together with what the store remembers of them, so a read that did not wait could see one without the other.

```mermaid
sequenceDiagram
    participant C as Whoever closes
    participant S as Store
    participant T as Its threads
    participant F as home.db
    C->>S: close
    S->>T: save the costs only in memory, take no new work
    T-->>S: queued work and running copies ended, connections closed
    S->>F: move the last writes in from home.db-wal
    S-->>C: done, or which file could not take them
```

No app or release contains this code.
