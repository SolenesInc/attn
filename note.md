When a terminal on another machine ends, you now see everything it printed. Before, the last lines could go missing: a command that printed a long result and exited at once could stop short on your screen, although the other machine had sent all of it.

```mermaid
sequenceDiagram
    participant O as Other machine
    participant H as Your machine
    O->>H: output 1, 2, 3
    O->>H: terminal ended, line closed
    H--xO: "got 1" (nobody listens any more)
    Note over H: Before: stopped here, 2 and 3 were lost
    Note over H: Now: goes on and shows 2 and 3
```

Your machine confirms each piece of output, so that a fast terminal cannot flood it. The other machine closes the line as soon as the terminal has ended, and a confirmation after that fails. Your machine took this failure for the end of the output, and threw away the pieces that had already arrived. It now reads on until there is nothing left.

Only the receiving side changed, and what the machines say to each other did not. So an updated machine shows the whole output of one that is not updated yet. The Rust version of the daemon, which is not in use yet, had the same mistake and has the same fix.
