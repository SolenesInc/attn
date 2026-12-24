# Tests that restart an outpost no longer race the home for it

A test that stopped a remote machine's daemon and started it again could fail with `already-running`. Something else had started that daemon first: the home machine.

That is what attn should do for a user. When the connection to a remote machine (an outpost) drops, the home dials again at once, and the dial starts attn there if it is not running. In a test, the dial and the test's own start raced for the same lock.

```mermaid
sequenceDiagram
    participant T as Test
    participant O as Outpost machine
    participant H as Home
    T->>O: stop or kill the daemon
    O--xH: connection closes
    H->>O: dial again, which would start the daemon
    Note over O: Before: the home's daemon could take the lock first
    O-->>H: Now: refused while the test holds it stopped
    T->>O: start the daemon
    H->>O: next retry connects
```

The test harness's fake ssh now refuses connections to a machine from the moment a test stops its daemon, or the daemon is killed, until the test starts it. A daemon that exits by itself is not held, because updates depend on the home bringing it back. A test that wants the home to restart the machine says so with `LetAHomeStart`.

Only the test harness and four test files change. attn itself behaves as before.
