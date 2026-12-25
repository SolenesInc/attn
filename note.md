The Rust daemon can now arrange desktops: make, rename, order, show and close them, and dock, move, resize, pop out and close the tiles on them. Before, it refused all of these. The app and every release still run the Go daemon, so nothing changes for a user yet.

One function answers every such request, `run_profile_action`. The client that asked gets the new arrangement first, then its answer, and only then do the other clients hear of the change. Whatever takes long, such as closing a terminal on another machine, is waited for after the client's next request may already run:

```mermaid
sequenceDiagram
    participant A as app that asked
    participant D as daemon
    participant S as store
    participant B as other apps
    A->>D: desktop_dock_tile
    D->>D: check the tile's params and its session
    D->>S: edit the arrangement as it is now
    D->>A: the arrangement
    D->>A: the result
    D->>B: the arrangement
```

A desktop that lost its last tile goes after 30 seconds, and Home stays unlisted while the modules or the surfaces are off, both as in Go. A request that names another profile's desktop, tile or session is refused with the code `cross_profile`.

About 90 desktop requests, valid and invalid, were sent to both daemons. The answers were the same but for one: an unknown seed gets a shorter message, because the garden is not converted.

Two limits hold until their features are converted. A crew member's session is not protected from closing, and no tile opens on a surface.
