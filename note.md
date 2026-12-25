# A delegation at an existing seed survives a daemon restart

When you send an agent to a seed that already exists and the daemon restarts while the agent starts, the delegation now finishes on that same agent.

Before, the restarted daemon found the seed taken and refused to go on: the delegation was reported as failed with "is being tended by …". The session it named was the delegation's own agent, which could still be running. Following the advice in that failure meant sending a second agent to the same work.

```mermaid
sequenceDiagram
    participant C as caller
    participant D as daemon
    participant S as seed
    participant A as agent
    C->>D: delegate at the seed
    D->>S: the seed is the agent's now
    D->>A: start
    Note over D: restart
    D->>S: is the seed free?
    Note over D,S: before: no, so the delegation failed<br/>now: it is held for this same delegation, so go on
    D->>A: wait until it is up
    D->>C: the delegation is done
```

The daemon records which delegation sent an agent to a seed. It now reads that record first, and asks whether the seed is free only when this delegation has not taken it yet. A seed that another agent holds is refused as before. Handing a seed over from one agent to the next already worked this way.
