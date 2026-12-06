# Claude's turn end comes from its mod

A Claude Code session under `/goal`, or any Stop hook that keeps Claude going, now shows as working for the whole turn. attn used to learn of a stop from its own command Stop hook, which runs at every stop, the refused ones included, so each unmet goal check was judged as the end of the turn while Claude worked on.

attn's mod wraps every Stop hook, so it knows whether one refused. It now reports the turn's end once: at the stop no hook refused, or when the turn ends after a refused stop (Claude Code's cap of 9 refusals, or an API error). attn no longer installs a command Stop hook for Claude.

```mermaid
sequenceDiagram
    participant C as Claude Code
    participant M as attn's mod
    participant D as daemon
    C->>M: Stop (goal not met)
    M-->>C: refused, nothing reported
    C->>M: Stop (goal met)
    M->>D: the turn's end, once
```

A session that was already running keeps the hooks of its launch, so it keeps the earlier behavior until it is reloaded; its mod reports nothing, so no stop is judged twice. A session whose mod never loads has no reporter of the turn's end.
