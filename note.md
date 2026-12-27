# The tests' stand-in app attaches again when its terminal stream is cut

When an app falls more than 16 MiB behind a terminal, the PTY host cuts its stream and the daemon sends `pty_desync`. The native app attaches again. The stand-in app in `internal/testworld` ignored the event, so a test awaiting a screen hung until its 60 s guard. This failed `TestAnAppThatStopsReadingAFloodingShellIsDroppedWhileAnotherAppKeepsWorking` in CI run 52119746301.

Only the test harness changes.

| Forced stall, on Linux | Result |
|---|---|
| Without the fix | hangs 2 of 2 |
| With the fix | passes 5 of 5, 2.8 s each |

The test that failed in CI passes 3 of 3 with `-race`. It never failed by itself locally, so that the CI runner was starved is inferred, not measured.
