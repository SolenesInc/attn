**Linux clippy runs beside a native landing from a Mac.**

A Mac's clippy also compiles the callers only macOS has, so a helper that only the Chromium tile calls
passed `land` and then failed main's Linux Native job as dead code, three times since 12-21.

```
land on a Mac ─┬─ checks on the Mac ──────────────────┬─ push
               └─ Linux clippy on the last runner ─ ─ ┘  refuses if it has rejected the code by then
```

The gate never waits for it, so landings take no longer. The cost: when the runner is busy, unreachable
or slower than the other checks, the landing goes through and CI checks it, as before. A landing from
Linux does not change, because its own clippy already sees this.
