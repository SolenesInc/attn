# A closed agent's retry now waits its five minutes

When mail arrives for an agent that closed its session to wait, attn first checks that its conversation can be resumed. If that check fails, for example because a plugin does not answer, attn says it will try again in five minutes. It did not keep to that. Any session on the machine that opened, closed or exited made attn check again at once, and each check of a plugin that does not answer takes up to ten seconds.

Now such an event leaves the planned retry alone. The mail still arrives at the next try.

```mermaid
sequenceDiagram
    participant M as Mail for the seed
    participant A as attn
    participant P as Plugin storage
    M->>A: message
    A->>P: can this conversation resume?
    P--xA: no answer in 10 s
    A->>A: try again in 5 min
    Note over A: some other session opens
    rect rgb(235,235,235)
    Note over A,P: before: asked the plugin again at once
    Note over A: now: waits for the retry
    end
    A->>P: can this conversation resume? (after 5 min)
    P->>A: yes
    A->>M: agent resumed, mail delivered
```

An event about sessions or crew members matters to a mailbox only when it gives the mailbox a reader, so attn still delivers at once if one has appeared. Everything that is a real reason to try again also still acts at once: a new message, a new tender, "Wake now", and an outpost or a worktree that is back.

The trade-off: if the cause clears up early, the mail can wait up to five minutes, where before an unrelated event might have delivered it sooner by luck.

The early check also hung a test on `main` now and then, because the check waited for a test clock that waited for the check.
