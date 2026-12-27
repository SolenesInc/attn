After a landing that changes the `attn` command, the daemon's build in CI should finish about 80 seconds sooner. Every daemon test and the app's acceptance run wait for that build.

All Rust jobs shared one set-up, and it made sure that the `attn` command was there. When its sources had changed there was none in the cache, so four jobs compiled it at the same moment: the Daemon build and the three jobs with clippy and the Rust tests. In run 52049864052 that took 78 seconds in each. None of them starts the command.

```mermaid
flowchart LR
  S[shared set-up<br/>without the command now] --> B[Daemon build]
  S --> C[Crates: lint, attnd, others]
  S --> D[Drivers; on the Mac Crates and Daemons]
  A[ensure the attn command] --> D
```

The jobs that run Go tests ask for it themselves: Drivers, and on the Mac Crates and Daemons. Drivers starts after the Daemon build. By then the job `CLI`, which checks the command itself, has usually put it in the cache.

No test changes. Landings that leave the command alone see no difference.
