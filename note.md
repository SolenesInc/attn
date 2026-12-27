# Closing and reopening a seed always starts a new version

When you close a seed's body in the editor, your next edit after reopening it is saved as a new version. If the app reopened the seed right after closing it, that edit could end up in the previous version instead. Now it always starts a new one.

The daemon handles most commands about an open document in the order the app sent them, but opening a document stood outside that order. So a reopen could get in before the close. The close then found the document still in use and did not end the editing session.

```mermaid
sequenceDiagram
    participant App
    participant Daemon
    Note over App,Daemon: Before
    App->>Daemon: close the seed
    App->>Daemon: open the seed
    Daemon->>Daemon: open runs first
    Daemon->>Daemon: close finds the seed in use, session goes on
    App->>Daemon: edit, saved into the old version
    Note over App,Daemon: Now
    App->>Daemon: close the seed
    App->>Daemon: open the seed
    Daemon->>Daemon: close runs, session ends
    Daemon->>Daemon: open runs
    App->>Daemon: edit, saved as a new version
```

Opening a seed that is already open now waits for what the same app sent about it earlier. Opening any other document still waits for nothing. Documents that are files keep their old behavior, because only seeds have editing sessions that end this way.

This order also made a test on `main` fail now and then. The test now forces it on every run.
