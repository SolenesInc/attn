The gate starts building attnd at once instead of after compile-go

A landing that changes Go and a crate of the daemon waited for `compile-go` before anything built attnd, the longest step of such a gate. Only the Go tests need that compile: Go shares no compile that still runs, so two at once do the work twice.

```mermaid
flowchart LR
  subgraph Before
    a[compile-go] --> b[build attnd] --> c[Go tests]
    a --> d[check-go]
  end
  subgraph After
    e[compile-go] --> g[Go tests]
    f[build attnd] --> g
    e --> h[check-go]
  end
```

The gate holds a lock while `compile-go` runs, and the landing tests wait for it before anything of theirs uses Go. If the compile fails, the gate stops the landing tests.

In a run of the real steps on oma, in a cache of its own, attnd began to build 2 s after the start, beside `compile-go`. On ai-sandbox `compile-go` takes about 16 s of such a gate, and that wait is what goes away. Stopped during the build of attnd, during the build of the Rust tests and during the link of the Go tests, the landing tests left no process behind a second later.
