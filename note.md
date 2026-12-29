A landing now shows up while it runs. On any development machine, `runlog` and the [history page](https://attn-test-history.int.caketroll.cloud/) list it with its age, its folder and the clones it uses.

Before, the gate wrote its record only when it ended, so a landing that was stuck looked like no landing at all. Now it writes the record at the start and again at the end:

```mermaid
sequenceDiagram
  participant G as gate or recheck
  participant F as attn-land-steps
  participant R as runlog, once a minute
  participant H as history page
  G->>F: started, verdict "running", process id
  R->>H: running
  G->>F: steps, clones, passed or failed
  R->>H: ended, with its steps
```

The process id tells a gate that still runs from one that was killed. A record that cannot be written prints a line and never fails the gate. The check that `land` repeats when `main` moved keeps a record too.

The gate no longer uploads test receipts, and `go tool test-history sync` is gone. `runlog` uploads them within a minute, also those of tests that an agent runs without landing. Each receipt now names the folder it ran in.

`scripts/measure-verification-cost.py` is gone as well. It built attn again and again to measure what the machines already record, so `runlog usual`, `runlog compare` and `runlog why` replace it.
