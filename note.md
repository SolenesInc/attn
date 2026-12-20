A fake PTY host for Wire tests: `scripts/fakeptyhost` takes `attn-pty-host`'s place for a daemon started as a program and relays each daemon connection back to the test, where `Terminals.ServePTYHost` answers the PTY host protocol on top of the existing fake terminals. Tests keep the same `Terminals` calls (`OnNextSpawn`, `OnSubmit`, `Stall`, …); the daemon and the protocol are unchanged. Only its contract test (against the real `ptybackend.WorkerBackend`) uses it yet; seed s-6keh91 moves the fake-terminal Wire tests onto it next.

```
attnd (program) ──unix──▶ fakeptyhost ──unix (ATTN_FAKE_PTY_SOCK)──▶ test: Terminals.ServePTYHost
```
