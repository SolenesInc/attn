Every attn now syncs the Notebook with its new sync engine, attnsync. Until now a separate program did it, written in Go and packed into attn. attnsync runs inside attn itself, and moves many small changes faster. It was in the last release already, behind a setting that only tests could turn on.

**What a person sees.** The states in **Settings → Machines** stay the same. An outpost shows how many items are left, and no bytes any more. The trash keeps each version that a sync replaced, not only the latest one.

**The update is the delicate part.** Both engines remember which files a home and its outposts last agreed on. Without that memory, a file that you deleted on one machine while the other was off looks like a new file on the other, and comes back. So on its first start, attn reads the memory of the old engine once and goes on from there:

```mermaid
flowchart LR
  subgraph before["attn 0.20.0 and older"]
    A[attn] -- starts --> G[Go sync program]
    G --- I[(its index)]
  end
  subgraph after["this attn"]
    B[attn with attnsync inside] --- T[(its own tables)]
  end
  I -. "read once, on the first start" .-> B
```

An example. The home and an outpost are in sync. You update the home, delete `old.md` there and edit `plan.md`. Then you update the outpost. It reads from the old index that both machines had `old.md` and that nobody touched it on the outpost, so it deletes it too. It takes the new `plan.md` without a conflict copy.

**One limit.** The home keeps no memory of what an outpost did but never sent. If you delete a file at an outpost before the outpost is in sync again, the file can come back once. If you edit one there, the edit can end up in a `*.sync-conflict-*` copy beside the home's file. So wait until every outpost shows in sync before you update. No text is lost in either case.

The tests for this start from folders that attn 0.18.0 and 0.20.0 really left behind, and update the two machines in both orders.

The old index stays on disk. The next landing removes the Go engine.
