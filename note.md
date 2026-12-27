# The phone terminal credit test no longer hangs when the home is slow

A phone that shows a terminal tells the home how many bytes it has room for. This is its credit. When a phone stops keeping up and more than 1 MiB waits for it, the home drops that output and sends one fresh screen instead, once the phone has at least 64 KiB of credit.

The test for this rule hung for 60 seconds on `main`. It granted the slow phone 256 KiB as soon as a second phone had seen all the output, and assumed that the home had already dropped the slow phone's output by then. On a busy machine it had not:

```mermaid
sequenceDiagram
    participant T as Test (slow phone)
    participant H as Home
    Note over H: 0.7 MiB waits for the phone, under the limit
    T->>H: 256 KiB of credit, too early
    H->>T: 256 KiB of old output, credit used up
    Note over H: more output arrives, past 1 MiB, old output dropped
    Note over H: the fresh screen waits for credit
    Note over T: grants no more, so the test hangs
```

The home is right to wait. A real phone grants credit again each time it takes output, and this test granted it only once. So only the test changed: it now waits for the home to say that the phone fell behind, and grants credit after that.

The slow phone also reads while it waits. A home that sends more than the phone has room for now fails the test. Before, the later grant could hide a small excess.
