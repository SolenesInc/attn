# Closing an agent frees its seed at once

When you close an agent before attn has recorded its first turn, its seed is now free as soon as the close is answered. Before, the seed stayed held for a moment longer: `attn home fix` named the closed agent as the one still fixing the paths, and delegating the seed again was refused.

| After you close the agent | Before | Now |
|---|---|---|
| `attn home fix` | "already open", naming the closed agent | Hands the seed to a new agent |
| Delegating the seed again | `seed already has a delegation being prepared` | Starts a new agent |

The seed was held by the delegation that started the agent, and that delegation ended only once its own background work noticed the agent was gone. The close now ends the delegation itself. This also holds when the close interrupts an agent that is still starting.

```mermaid
sequenceDiagram
    participant U as You
    participant C as Close
    participant D as Delegation
    participant S as Seed
    U->>C: close the agent
    C->>D: mark it failed (new)
    D->>S: seed is free
    C-->>U: closed
    Note over D: its background work ends later, as before
```

This turned `main` red once, in CI run 52008747873.
