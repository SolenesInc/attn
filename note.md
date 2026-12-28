# A working agent no longer shows as stuck after a late state read

An agent that starts to work just as attn starts, or reconnects to, its terminal now stays shown as working. Before, attn could show it as stuck after 90 seconds, and agents that wait for it could be told that nothing would wake them.

attn keeps terminals in a separate host process. For a terminal on a host it already listens to, attn learned the state in two ways at once: from the host's live stream, and from one read of the current state, in case something happened before the stream covered that terminal. Nothing ordered the two, so an old read could be recorded last.

```mermaid
sequenceDiagram
    participant H as Terminal host
    participant R as One-off read
    participant S as Live stream
    participant D as Agent's state in attn
    H->>R: idle
    Note over H: the agent starts to work
    H->>S: working
    S->>D: working
    R--xD: idle (before: recorded last. Now: dropped)
```

Once the stream has told of a terminal's state, attn drops the one-off read, because the stream carries everything after that. If the stream has said nothing yet, the read still counts.

The order in which reports arrive decides, not their timestamps, so a computer clock that is set back cannot hide a real change.

This was the cause of one failed run of the test for stuck child agents on `main`.
