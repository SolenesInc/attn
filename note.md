CI's Script tests job on `main` ends again. Since "Build main in the gate's own clones in the background" landed, it had waited forever, and every later run on `main` queued behind it.

On a machine with less than 24 GB of free memory, Rust builds take turns, so that two of them do not use up the memory. One test starts two gates and waits until both run at the same time. On such a machine the second gate waits for the first one's turn, the first waits for the test, and the test waits for the second:

```mermaid
flowchart LR
  T[test] -->|waits until it runs| B[second gate]
  B -->|waits for the build turn| A[first gate]
  A -->|waits until it may end| T
```

The machine where the test was written had enough free memory, so the test passed there. Real gates are not affected, because a real first gate ends by itself.

The test now switches the turns off in its own copy of the scripts. If a gate or a build that it waits for fails, or has to wait for something itself, the test now says so and fails within seconds.
