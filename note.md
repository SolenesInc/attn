# The Go tests' Rust programs no longer build from nothing

Some Go tests start two small Rust programs, the drivers. Every gate compiled them and all they need, 288 crates, in the empty folder of a new worktree. Now they build in the clone that the machine keeps, where most of it is compiled already. The attn CLI, which the same step built when a landing changed it, moves there too.

```mermaid
flowchart LR
  subgraph Before
    a[new worktree, empty] -->|288 crates| b[drivers]
  end
  subgraph Now
    c[kept clone] -->|only what changed| d[drivers]
  end
```

| Step | Before, three gates on oma | Now, trial on oma |
|---|---|---|
| go test binaries | 151 to 187 s | 6 to 8 s |
| Rust drivers, eight commits after the last build | in the step above | 28 s |

The trial ran two tests, while two gates ran beside its second half. The first build on a machine takes longer once: 87 s for the drivers and 68 s for the CLI.
