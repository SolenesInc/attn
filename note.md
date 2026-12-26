# A test's fake Codex no longer forgets one of two terminals

Nothing changes in attn itself. A test that sometimes waited a minute and then failed now gets its answer.

The test opens one Codex conversation in two terminals on another machine, restarts attn there, and reloads one of the terminals. Both terminals then ask the stand-in for Codex's server to open the same conversation again. When both asked within about a millisecond, the stand-in opened it twice and kept only the later one.

```mermaid
sequenceDiagram
    participant A as First terminal
    participant S as Stand-in Codex server
    participant B as Reloaded terminal
    A->>S: open the conversation
    B->>S: open the conversation
    Note over S: before: two copies, the later one stays
    S-->>B: the answer ended
    Note over A: hears nothing, its title stays busy
```

The first terminal never heard that the answer had ended, so its title kept saying "busy" and the session kept showing as working.

The stand-in now opens one conversation at a time, so the second request joins the copy that the first one opened, and both terminals hear the end. The real Codex server already queues such requests.

Before the change, one terminal went unheard in all 5 of the 8 logged runs where the requests met. After it, both terminals heard the answer in all 12 runs. The fault was in the stand-in, so it says nothing against either the Go or the Rust version of attn's daemon.
