attn no longer misses a run that is over before attn looks at the agent again, such as one that fails at once. Your turn opens, and messages that waited for the agent are delivered. This used to need the experimental switch **Catch fast runs**, which was off by default. Now it always works this way, and the switch is gone.

attn does not follow an agent's state continuously. Each sign of activity is noted at once, and a check soon afterwards decides which state the agent is in. When a run started and ended before that check, the agent was idle before and idle after, so attn saw no change: no turn opened, and nothing told attn to deliver the waiting messages.

attn now remembers that the agent was working. The next check first counts the missed run and then applies the state the agent ended in:

```mermaid
sequenceDiagram
    participant A as Agent
    participant N as attn
    participant U as App
    Note over A,N: A message waits, because you stopped the agent
    A->>N: starts the run you asked for
    A->>N: ends the run
    Note over N: The check runs only now
    N->>N: counts the run, then sets idle
    N->>U: idle, with your turn open
    N->>A: you have unread messages
```

The app goes straight to the final state. It never shows "working" for a run that is already over.

In Settings → Experimental, the last row under Agents, **Catch fast runs**, is what goes away:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/74f6e57814e3928b26e5e55cbe4697276525a002598768f19873c9e59f0ccbcc.png)

An update deletes the stored value, so a home that had the switch off gets the behavior too, and `attn settings` no longer knows `state_replay_enabled`.

One gap stays. Codex sessions that run hidden on the shared Codex server can still lose such a run, because an earlier step drops the end of a turn whose start attn had not yet applied.
