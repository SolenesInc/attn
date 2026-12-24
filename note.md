attn's daemon is being rewritten from Go to Rust, one package at a time. This landing converts the part that keeps terminals and chat agents alive while the daemon restarts. No app and no release uses it yet, so nothing changes for anyone who runs attn.

A terminal in attn does not run inside the daemon. It runs in a separate program, the terminal host. When the daemon stops, the host keeps running, and the next daemon finds it again. Chat agents have a host of the same kind.

```mermaid
flowchart LR
  D[Daemon] -->|starts, and finds again| H[Terminal host]
  D -->|starts, and finds again| A[Chat agent host]
  H --> T[Your terminals]
  A --> C[Your chat agents]
  H -.->|writes who and where it is| R[(Record on disk)]
  A -.-> R
  R -.->|read by the next daemon| D
```

The Rust can now read and write those records, speak the hosts' protocol, keep the stored builds of the host program, start and stop the host of chat agents, and end the hosts of a data folder that goes away. The records are the same bytes as Go's, because a daemon in one language must find what the other one started. A test compares them with values that the Go code prints.

One fix reaches Rust that landed earlier. On a Mac, a program that starts at the wrong moment can inherit a connection that attn opened for something else, and then that connection stays open for as long as the program runs. Go prevents this with a lock around the start of every program. The Rust now has the same lock, and the parts that open pipes and sockets use it.

The new Rust has run on Linux only. GitHub has too few Macs today, so a run on one is still waiting, and what it shows will be fixed at once.

The code that uses these hosts for terminals comes next, and after it the code that talks to each chat agent.
