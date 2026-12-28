Five tests of chats that cannot stop their agent no longer wait 5 seconds of real time for each refusal. Run alone, the five take 6 seconds together instead of 38. Nothing changes for a person who uses attn.

Each agent of a chat runs in a small host process, and attn asks that host to stop it. The tests need a host that says no. They used to take the host's socket away, so that attn got no answer at all. When a connection breaks, attn waits up to 5 seconds to see whether the host has ended, because that is how a host ends. So the tests waited for something that does not happen with a host that is alive: it answers a refusal with an error.

```mermaid
sequenceDiagram
    participant A as attn
    participant H as host
    Note over A,H: before
    A->>H: stop the agent
    H--xA: connection breaks
    Note over A: waits up to 5 s for the host to end
    Note over A,H: now
    A->>H: stop the agent
    H->>A: error: refused
    Note over A: goes on at once
```

The tests now put a stand-in at the host's address that answers each request with an error, and give the address back afterwards. No check in them changed, and attn's own wait is the same.
