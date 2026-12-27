# Two gates on one machine no longer wait for each other's clone

The gate compiles Rust in clones that the machine keeps. There was one for each part of the gate, and a gate keeps it while its tests run. A second gate had to wait.

```mermaid
flowchart LR
  g1[gate 1] --> c1[clone]
  g2[gate 2] --> c2[clone 2]
  g3[gate 3] -. waits .-> c1
```

| Second of two gates, 27 December | Waited |
|---|---|
| ai-sandbox | 208 s |
| oma | 217 s for clippy, 309 s for the tests |

- The second clone is made when two gates first meet. Its first build starts from nothing.
- With less than 24 GB of free memory the builds still take turns.
