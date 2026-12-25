Pressing Tab to move a paragraph into the block above no longer loses it when an agent rewrites that block at the same moment. Before, the rewrite arrived with a list of contents that did not know your paragraph, so it removed the paragraph and everything you typed in it.

```mermaid
sequenceDiagram
    participant You
    participant Daemon
    participant Agent
    Note over You,Agent: Toggle "Title" with "Kid" inside, paragraph "After" below it
    You->>Daemon: Tab moves "After" into the toggle, then you type
    Agent->>Daemon: replace the toggle, made before your Tab arrived
    Daemon->>Daemon: move "After" out, replace, move "After" in again
    Daemon-->>Agent: new title, "Kid", "After typed"
```

A rewrite, called a replace here, carries the whole block with everything inside it. The daemon now takes your paragraph out before the replace and puts it back after it. If the new block cannot hold others, for example because it became a divider, your paragraph returns to where it was before the Tab.

Tab and then Enter needed one more rule. When one side moves a paragraph while the other side splits it, both halves now move together. Before, the new half stayed behind in one window and moved in the other.

The daemon, the app and the phone read the same example cases for this, so they agree on the result.

One case stays as it was. When you move a paragraph out of a block with Shift-Tab while somebody deletes that block, the paragraph can still be lost.
