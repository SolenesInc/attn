# One command sets the Rust daemon beside Go's

`scripts/daemonperf` takes a built Go `attnd` and a built Rust `attnd`, runs both on the same made-up homes, and prints one table with a verdict per row. It builds nothing and starts no real agent. It is how phase 4 of the daemon's move to Rust finds where Rust is worse.

```
$ go run ./scripts/daemonperf -go <attnd> -rust <attnd> -attn <attn> -pty-host <host>
| Measure | Home  | What                                          | Go             | Rust           | Rust / Go | Verdict   |
| latency | empty | seed show, daemon CPU each (ms)               | 4.40 (...)     | 13.0 (...)     | 2.95      | **worse** |
| idle    | large | 20 quiet terminals: daemon wake-ups (/s)      | 131 (...)      | 26.0 (...)     | 0.20      | better    |
```

It measures binary size, start, key echo, first screen, garden reads and pushes, a stand-in agent launch, idle CPU and wake-ups, and memory over light use.

```mermaid
flowchart LR
  C[daemonperf] --> H[made-up home: empty or large]
  H --> G[Go attnd]
  H --> R[Rust attnd]
  G --> T[one table]
  R --> T
```

A whole run takes over six hours, or about three with `-concurrent`. Memory has one run of each daemon, so those rows say "one sample" instead of a verdict. The macOS half compiles but has not been run yet.
