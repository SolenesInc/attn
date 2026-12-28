# A closed worker's link opens its seed when nothing can bring the worker back

A worker is an agent that a bot started. When you press the link to a closed worker, attn shows a card with a button that resumes it. Some days after a worker closes, its conversation is deleted, and that button could then only fail. Now the press opens the worker's seed instead, where its task and its result still stand.

The app cannot know by itself whether a conversation is deleted, so it asks the daemon first and opens one thing once, never the card and the seed after it:

```mermaid
sequenceDiagram
    participant You
    participant App
    participant Daemon
    You->>App: press the link to a closed worker
    App->>Daemon: can this conversation come back?
    alt it is deleted
        Daemon-->>App: no, it is gone
        App->>You: the worker's seed
    else it can come back, or the daemon cannot tell
        Daemon-->>App: yes, or no answer
        App->>You: the card, as before
    end
```

If you switch to another profile before the answer comes, nothing opens. Links to agents that no bot started work as they did.

Two places still show the card: an id that you press in a terminal, and a worker that closed while the app was running, until the app asks the daemon about it again.

## What a module can read about seeds

A module's screen can now ask for seeds by their ids, so one question fetches the titles of many. An id that the profile does not have is left out. Each seed also says when it was finished:

```luau
local found = read.seeds({ ids = { "s-7k3f9m", "s-4gh2ab" } })
-- found.seeds[1].closed_at is "2026-11-02T08:00:00Z", or nil while the seed is open
```

Nothing on screen uses this yet. The list of a bot's workers in the bot's details will: it sorts finished workers by the time they finished. What counts as a worker also moved into one file of the bots module, so that this list and the line in the chat agree.
