An open agent whose seed is already harvested or withered — most visibly a finished bot worker reopened beside its bot's chat — now shows its seed's title and **Harvested** / **Withered** state in the tile header instead of the bare seed id and **Unknown**, without idle tiles issuing per-push reads.

### Why it happened

The daemon's garden push already pins closed crown seeds for open sessions (while the board, list, and counts keep them hidden), and drops them when the session closes. Reopening a closed chat session only emits `SESSION_REREGISTERED`, which was missing from `seeds_shown` in `rust/attnd/garden/src/serving.rs`, so `project_garden_seeds` never ran to push the closed seed back to open clients.

```mermaid
sequenceDiagram
    participant App
    participant Daemon
    Note over App,Daemon: Worker harvests seed & closes → seed dropped from live window
    App->>Daemon: session_reopen (finished worker)
    Daemon->>Daemon: SESSION_REREGISTERED → project_garden_seeds
    Daemon-->>App: garden_seeds_changed (pinned harvested seed)
    Note over App: Header renders "Tap letter draft · Harvested" (0 reads on idle pushes)
```

### Real app check

Reopened finished worker ("Tap letter draft") beside its bot Iris's chat in dark mode — look at the right tile's header showing **Tap letter draft** and **Harvested**:

![Finished worker header in dark mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2a5825b5549d5aa31decaf4dfe5eccc7c1fa723197af4cefff29c436b7b619c7.png)

Same reopened finished worker beside Iris's chat in light mode — look at the right tile's header showing **Tap letter draft** and **Harvested**:

![Finished worker header in light mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f53f86310227bf1b75287a51ea2cdfde9474ea843d00c4d659d429b06393bc90.png)
