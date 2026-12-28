# A chat that cannot store its work now shows as failed

When attn cannot write to a chat's storage, for example because the disk is full, the chat pauses. Until now its session stayed shown as working, or as waiting for approval, for as long as the failure lasted, and also after a daemon restart. It now stops showing as working and says that the run failed. The next message tries again.

A chat tells its session about each turn with a number, and the session ignores a number that is not higher than the last one. The number was the chat's position in its own storage. A paused chat cannot move that position, so "this run failed" had the same number as "this run works", and the session ignored it.

Now a chat that could not store anything takes the next free number instead:

```mermaid
sequenceDiagram
    participant C as Chat
    participant S as Session
    C->>S: 9: works
    Note over C: storage fails, position stays 9
    rect rgb(90, 50, 50)
    C--xS: before: 9: failed (ignored)
    end
    C->>S: now: 10: failed (taken)
    Note over C: storage works again, position 10
    C->>S: 11: works
```

After a daemon restart the chat first asks its session for the last number, so the same holds there. A chat whose storage cannot even be opened when the daemon starts is shown as failed too.

One narrow case is left. If the daemon stops just after a chat's agent ended and before the next one started, and storage then fails while the daemon starts, that chat can still show as working. This was found by reading the code, and nobody has seen it happen.
