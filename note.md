attn no longer carries the Go sync program that synced the Notebook until version 0.20.0. Since [c0192ad578](https://land-feed.caketroll.cloud/SolenesInc/attn/c0192ad), attnsync does that inside attn on every machine, so nothing started the program any more.

```mermaid
flowchart LR
  subgraph before
    D1[attnd] -->|"unpacks, starts, watches"| G[Go sync program]
    D1 --> S1[attnsync]
  end
  subgraph now
    D2[attnd] --> S2[attnsync]
  end
```

With the program go its build steps on each platform, the check that a release carries it, and the code that could choose between two engines. Building attn is one step shorter.

**What stays.** An attn that updates from 0.20.0 or older still reads the index of the old engine once, on its first start, and leaves it on disk. The index can go when no machine updates from those versions any more. Two more updates are tested now: an outpost that updates last, after the others changed files, and a machine that went back to the older attn for a while and is then updated again.

**What to know before you update.** The changelog and the guide now say to update your machines right after each other. Until an outpost shows in sync again, a file that you delete there can come back, and an edit there can become a `*.sync-conflict-*` copy beside the home's file.
