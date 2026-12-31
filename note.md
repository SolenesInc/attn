When you point a profile at another Notebook folder, its outposts now switch over without a brief sync error on the home, and without the 2-second pause that followed it.

Each machine copies Notebook files with its own sync engine, and an engine works with one fixed set of folders. A folder change therefore replaces the engine at the home and on every outpost. The home used to tell the outposts first and stop its own old engine later, once the new folder was prepared. An outpost that was quicker hung up on an engine that still ran, so the home took a planned change for a broken connection.

Before, when the outpost was quicker:

```mermaid
sequenceDiagram
    participant H as Home
    participant O as Outpost
    H->>O: new folder list
    O->>O: replaces its engine
    O--xH: stream closes
    Note over H: shows "the peer closed the connection", waits 2 s
    H->>H: replaces its engine
    H->>O: opens the next stream after the wait
```

Now:

```mermaid
sequenceDiagram
    participant H as Home
    participant O as Outpost
    H->>H: stops its old engine
    H->>O: new folder list
    O->>O: replaces its engine
    H->>H: starts its new engine
    H->>O: opens the next stream at once
```

This turned main's CI red. In that test time moves only when the test moves it, so the 2-second wait never ended.

One case keeps the old pause: when the home cannot prepare the new folder, for example because a file is in its place, its engine stays as it is while the outposts still get the list. The home then reports the folder's own error.
