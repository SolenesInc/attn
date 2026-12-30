When a chat run fails or is stopped, any message the user sent that no agent has read leaves the chat and comes back to the message box—with its pictures, in order, ahead of whatever the user typed meanwhile. This now happens once and reliably even if the app closes, two apps are open, or the daemon restarts in between. Messages from bots, other agents, and attn stay queued in the chat rather than entering the user's draft, and any queued `/compact` is dropped on failure with a `Compaction failed` notice instead of running later on its own.

Previously, returning waiting messages on Stop lived in desktop client bookkeeping (`talk.stops`) and failed runs left waiting messages behind in the chat. Moving the return into the daemon's chatlog commit makes failure and Stop follow one atomic path across every client, while letting the desktop drop its local stop bookkeeping.

This diagram shows how a failed run or Stop moves unread user messages back to the stored draft while keeping in-doubt steers from running twice:

```mermaid
sequenceDiagram
    participant Person
    participant Daemon as Daemon (chatlog + mapper)
    participant Agent as Agent (Claude / ACP / Attnx)

    Person->>Daemon: Send message A (and picture B) while run 1 works
    Agent-->>Daemon: Run 1 fails (or Person presses Stop)
    Daemon->>Daemon: Single commit: mark A, B unsent, prepend ahead of draft, drop queued /compact
    Daemon-->>Person: Broadcast updated draft once (survives restart & closed app)
    alt Agent held a steer and has no background work
        Daemon->>Agent: End agent; ignore any further output lines once closed
        Note over Daemon,Agent: Attnx sets stop_on_open so the next process clears queued steers before new work
    else Agent has active background work (Claude / Attnx)
        Note over Daemon,Agent: Keep agent alive and leave held steers waiting
    end
```

Boundaries and trade-offs:
- The phone client keeps its existing Stop handling alongside the daemon draft update so older and newer phone builds stay compatible.
- A dying agent whose run already closed has its remaining output lines passed over before parsing (while its exit and journal offset still advance), preventing a dying process from opening a second run or overwriting the standing failure.
- For Attnx, an ended process with steers left sets `stop_on_open` so the next process sends `stop` on open to clear any stale queued steers; any still-stored bot/agent message then goes out under a fresh request id.
