# The gate's build folders stay on the machine

The gate compiles Rust in clones that the machine keeps, so a landing compiles only what changed. mbx held the build folders of these clones in its own store and could delete them when the store was full. The next gate would then have compiled everything, 6 to 8 minutes.

```mermaid
flowchart LR
  subgraph before
    c1[clone] -->|link| m[mbx's store, deletes the oldest]
  end
  subgraph now
    c2[clone] --> t[its own folder]
  end
```

| | Before | Now |
|---|---|---|
| Who may delete the folder | mbx, when its store is full | the gate, over 32 GB |
| Which process Linux ends first when memory runs out | any large one, also an agent | the gate's build |
| What the gate says then | that a compiler was killed | that memory ran out |

Folders that exist are moved, not built again.
