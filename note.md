The Rust daemon can now take the files, drafts and quick captures that a user writes for an agent, and it shows the open asks. The Rust daemon is still not part of any app or release, so nothing changes for users yet.

A file that is attached to an ask, a capture or a module arrives in pieces. The daemon writes the pieces to a staging file, checks its size and type once all are here, and then moves it to its place in one step. If the daemon stops in the middle, the next start finishes or removes what was left. Go kept the database row and the file together with one lock, and the Rust does the same:

```mermaid
sequenceDiagram
    participant App
    participant Daemon
    participant Disk
    participant DB as Database
    App->>Daemon: piece of a file (offset 0)
    Daemon->>Disk: write to the staging file
    App->>Daemon: last piece
    Daemon->>Disk: sync, read type and size, rename into place
    Daemon->>DB: mark the file as ready
    App->>Daemon: send the quick capture
    Daemon->>DB: message, files and capture in one commit
```

To check that both daemons behave the same, one test data folder was made with the Go daemon and copied. About 80 requests then ran on each copy. The answers, events, files and database rows were the same, apart from one thing: on a refusal, Go also sends an empty `result`, and Rust leaves it out. No client reads it.

Not here yet: opening, answering and closing an ask. That is the next landing, on seed convert-daemon-s-asks-go-rust.
