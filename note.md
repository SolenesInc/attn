The Go copy of attn's Claude SDK port is gone. Nothing changes for anyone who runs attn: every build carries the Rust port, `rust/attn-claude-sdk`. Only tests still ran the Go one.

```mermaid
flowchart LR
  subgraph Before
    S1[recordings of the real SDK] --> G[Go port]
    S1 --> R1[Rust port]
    G -. compared .- R1
  end
  subgraph After
    S2[recordings of the real SDK] --> R2[Rust port]
  end
```

**What judges the Rust port now.** Every check reads what the real SDK did, and none reads Go.

| Check | Before | Now |
| --- | --- | --- |
| Each option and each pair of options (2,277 cases) | through a Go core beside the Rust one | `tests/sweep.rs` |
| One table row per row of the SDK's contract | Go only | `tests/contract.rs` |
| Recorded sessions and transcript cases | against the Rust port | the same, in `internal/sdkparity/portdriver` |
| The port beside the real SDK on real CLIs, each night | Rust port | unchanged |

**What is lost.** The scenarios that wait for minutes, such as a 10-minute limit, ran at landing on a fake clock. The Rust port runs them only in the nightly matrix. The weekly mutation job measured the Go code alone, so it is gone, with its list of gaps.

**Classification files.** A `ported` line named the Go identifier that served the row. It now holds only the row and its status.
