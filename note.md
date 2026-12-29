attn's tests can now run the Notebook sync on **attnsync**, a sync engine that is a part of the daemon. Nothing changes for anybody who runs attn: only a test can choose it, and the Go program still syncs every real Notebook.

Today the daemon starts a second program, written in Go, for each machine that syncs a Notebook. attnsync does the same work in the daemon's own process. The user decides later whether it takes over, once the results of its runs are in.

```mermaid
flowchart LR
  subgraph today["Everybody"]
    d1["attnd (daemon)"] --> g["Go sync program"]
    g --> n1[("Notebook folder")]
  end
  subgraph tests["Tests that ask for it"]
    d2["attnd with attnsync inside"] --> n2[("Notebook folder")]
  end
```

How a daemon picks its engine: it looks for `ATTN_HARNESS_NOTEBOOK_ENGINE=attnsync`, and listens to it only beside `ATTN_HARNESS_DATA_DIR`, which marks a test's own data folder. It is not a setting.

**The change from one engine to the other.** The Go program remembers in its index what the machines last had in common. On its first start, attnsync reads that index once. Without it, a file that one machine deleted while the other was off would look like a new file and come back. An example: the home and an outpost both have `plan.md`, the outpost goes off, and somebody deletes the file at the home. Then both machines start with attnsync. The outpost still knows from the index that `plan.md` was on both, so it deletes its copy too.

**Two machines on different engines** sync nothing with each other. Each one says which of the two to update, and both go on once they match.

**A fault in the engine** can no longer end a separate program, because there is none. When the engine panics, the Notebook shows a sync error with the reason, and the daemon opens the engine again.

A home move still needs the Go program. With attnsync it follows in the next landing, and so does the run of these tests in CI.
