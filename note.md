Under Claude Code's `/goal`, your own words (Quick Capture, ask answers, annotations) no longer wait in the mod's band until the goal ends, which can be hours. From the goal's first "not met" until the turn ends, attn types them into the terminal, and Claude takes them at its next tool call as yours. Agent mail still waits for the turn to end.

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Mod as Claude mod
    participant Claude
    You->>attn: annotation while /goal runs
    attn->>Mod: deliver
    Mod-->>attn: held (band)
    Claude->>Mod: Stop refused: goal not met
    Mod-->>attn: give back, join the turn
    attn->>Claude: types the words
    Claude->>Claude: takes them at the next tool result
```

The switch fires on any blocking Stop hook, since a mod can't tell which hook refused the stop. Seed s-6286gf plans a daemon-owned "overtime" state that replaces it and extends the idea to very long runs and other harnesses.
