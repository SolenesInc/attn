# A test that waits in vain for a session's state says what it saw

When a test waits for a session to reach a state and it never does, the failure now lists every state the test's app was shown, in order. It also marks the updates that an earlier wait had already used, because a wait never takes the same update twice.

```
still awaiting an update of session e3ca5a0d…; this peer was shown:
launching, working (heartbeat_busy) to an earlier wait, working (bracket_open),
working (program_working) after fakeagent.HangGuard=1m0s
```

A test about an agent's long run failed once on a Mac this way. Its output could not tell whether the daemon never sent the state or the test had already used it. About 1,670 runs of the Rust daemon and 860 of the Go daemon on Linux, many with delays or slow writes forced in, did not reproduce it. The next failure answers that question by itself.

Only the tests change. Which updates a wait accepts stays the same.
