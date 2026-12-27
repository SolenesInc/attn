# The gate compiles attnd and its tests in one call

A gate that needs the daemon and its unit tests compiled them one after the other. Each uses about one core, so the machine mostly waited.

```mermaid
flowchart LR
  subgraph before
    a[attnd] --> b[attnd's tests]
  end
  subgraph now
    c[attnd]
    d[attnd's tests]
  end
```

| oma, after a change to a type that all of attnd uses | Time |
|---|---|
| attnd, then its tests | 222 + 223 s |
| Tests and all crates below them, alone | 209 s |

The two builds also undid each other. The store builds attnd with two variables that the tests did not get, so Cargo took each result as out of date for the other, also when nothing had changed. The tests now get the same variables.

- The gate does it only with 24 GB of free memory, the limit for two Rust builds. Otherwise it builds one after the other, as before.
- The Go tests start when both are done.
