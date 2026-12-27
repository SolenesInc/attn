# A video across the window no longer lets keys through to the ask it hides

attn's own video player can show a recording across the whole window, from an ask or from a tile. Two things went wrong while it did.

**An ask could be sent unseen.** With a recording from an ask across the window, Cmd+Enter still sent the answer below it. Now no key acts on that ask until the recording goes back to its place.

**Arrange opened out of sight.** Arrange moves tiles with the arrow keys, and it opened below the video. Now it ends the full-window video, and has its keys.

The player now follows the same rule as [module screens](https://land-feed.caketroll.cloud/SolenesInc/attn/7ea5e82):

```mermaid
flowchart LR
    M[Module screen across the window] --> R{Shared rule}
    V[Video across the window] --> R
    R -->|it is beside an ask| A[The ask gets no key]
    R -->|it is from a tile, and Arrange, Overview, Home or the asks open| E[It goes back to its tile]
    R -->|a palette or a dialog opens| S[It stays]
```

So a tile's video now also goes back to its tile when Overview, Home or the asks open. The player runs on macOS only and stays behind its experimental setting.
