A test of the event bus failed on `main` now and then, though the bus was working. It now passes however late the machine runs the consumer it watches.

The test turns a consumer off, publishes an event, and checks that the consumer got nothing. It waited only for a second consumer to receive the event, then turned the first one back on and checked. If the first consumer's task was slow to wake, it found itself enabled again and correctly received the event, just before the check.

```mermaid
sequenceDiagram
    participant T as Test
    participant O as other
    participant S as saver (disabled)
    T->>S: publish "a" wakes saver
    T->>O: publish "a" wakes other
    O-->>T: received "a"
    Note over T: before: turn saver on, then check
    S-->>T: now: saver has handled its wake
    Note over T: check that saver got nothing, then turn it on
```

The signal already existed: the bus holds the test clock from the moment it wakes a consumer until that consumer is done. The test now waits for the clock to be free.

With the slow wake forced, the old test failed 5 of 5 runs and the new one passed 5 of 5. If the bus ignores the off switch, the new test still fails. No product code changed.
