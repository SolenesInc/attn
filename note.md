# A test of a waiting agent no longer hangs

One test on `main` sometimes never ended. In one CI run it stood for 54 minutes, until the job's limit cancelled it. The test sends mail to an agent that closed itself to wait, while the storage of that agent's conversation does not answer. Users see no change.

Tests move the daemon's clock by hand. Before each step they wait until the daemon says that it is idle, which should mean that it has done all it can. Two things broke that:

**The daemon said "idle" too early.** After a session closes, the daemon ends its terminal in the background, and that work did not count as busy. So the test went on, and its mail met the late exit of the closed session:

```mermaid
sequenceDiagram
    participant T as Test
    participant D as Daemon
    participant P as Plugin with the conversation
    T->>D: the agent closes to wait
    D-->>T: idle, while the terminal still ends
    T->>D: mail for the agent
    Note over D: the terminal's exit arrives and also looks for mail
    D->>P: can this conversation go on? (busy, limit 10 s)
    Note over P: does not answer
    T->>D: wait for idle, then step 10 s
    Note over T,D: the test waits for the daemon, the daemon for the step
```

The daemon now stays busy until the terminal is gone. It does not when the terminal runs on an outpost: there it waits for another machine, and a lost link is only noticed when the clock moves.

**The test's stand-in plugin stopped listening.** The daemon regularly asks a plugin whether it is healthy. When the clock moved between the question and the answer, the daemon refused the late answer, and the stand-in could not read that refusal. It now passes over it.

The test hung in 32 of 2,058 runs under load before, and in 0 of 2,075 now.
