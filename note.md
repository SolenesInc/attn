# The gate's build folders lose only what no build uses

When a kept build folder passes 64 GB, the gate first removes old compiler state. It went by age, which finds nothing on a busy day, and then it would empty the folder. Now it goes by crate: the two newest states stay, one for the program and one for its tests.

```mermaid
flowchart LR
  a[over 64 GB] --> b[delete superseded state] --> c{still over?}
  c -->|no| d[keep the rest]
  c -->|yes| e[empty the folder]
```

| ai-sandbox, second tests clone | Before | Now |
|---|---|---|
| Deleted first | 0 GB | 22 of 64 GB |
| Next gate builds | everything, 6 to 8 minutes | only what changed |
