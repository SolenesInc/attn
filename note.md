When a start goes to the least busy machine, attn counts the starts it already sent to each one, also those that have no session yet. Without that, two starts at the same moment would both see the same idle machine and go there together. The daemon in Rust, which does not ship yet, can now do this count too.

A pick is one step: count what is on its way, choose, reserve the choice. The next pick waits for that step and sees the reservation. It goes away once the start is stored.

```mermaid
sequenceDiagram
    participant A as First start
    participant P as Picks
    participant B as Second start
    A->>P: count, choose studio, reserve it
    B->>P: count
    P-->>B: studio has one on its way
    B->>P: choose laptop, reserve it
    A->>P: stored, reservation ends
```

The Rust daemon also checks the `delegation.routing` setting now, and refuses as the Go one does:

```
delegation.routing: no machine or group "nowhere"; machines: home, oma; groups: none
```

Nothing calls the reservations yet. Starting a repository on another machine will use them first, then delegation.
