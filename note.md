A test that restarts attn no longer fails now and then with "the restarted daemon asked for 0 verdicts, want 1".

Tests run attn's timers on a clock they step by hand. After a step, the test waits until the clock says "idle", which means that attn has done all it can. One kind of work was missing from "idle": what a timer started when somebody other than the test had fired it. A stand-in agent does that each time it writes its transcript, so that attn reads the new lines at once.

When that landed just before the test's own step, the step found no timer left and "idle" came too early:

```mermaid
sequenceDiagram
    participant A as Stand-in agent
    participant T as Test
    participant D as attn daemon
    A->>D: fire the transcript timer
    T->>D: step 1.5 s
    D-->>T: stepped, no timer was left
    Note over D: before, the clock said idle here
    T->>T: count the verdicts asked for, 0
    D->>D: read the transcript, ask for the verdict
    Note over D: now, the clock says idle here
```

The clock now stays busy until the work of every fired timer has ended, whoever fired it. The Go tests, the Rust tests and the app scenarios all read this clock, so the same early "idle" is gone from each of them. attn outside a test has no such clock and behaves as before.
