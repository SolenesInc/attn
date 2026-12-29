# Retrying a failed launch keeps you on its tile

When an agent fails to start, its tile offers Retry. With the agent queue on, pressing Retry used to throw you out of the tile and into the next waiting agent. Now you stay, whether the launch starts or fails again. Change… works the same way, because it retries too.

A failed launch waits for you like any agent that needs an answer, so it has a turn in the queue. Retry ends that turn, and the app read every ended turn on screen as "done here, show me the next one". The app now marks the agent before it sends the retry, and the queue leaves you there. Settling the failed launch yourself still moves you on.

```mermaid
sequenceDiagram
    participant You
    participant App
    participant Daemon
    You->>App: Retry
    App->>App: mark: stay on this agent
    App->>Daemon: retry the launch
    Daemon->>App: its turn has ended
    Note over App: before: opened the next agent<br/>now: stays on the tile
    Daemon->>App: started, or failed again
```

Two smaller things on the same tile changed:

- An agent started by repository has no folder until its launch finds one, and until then it was named by its id, such as `2e96b3ec-cb42-…`. If an earlier step failed, it kept that name. It is now named after the repository, in the app, on the phone and in the command line's lists. This name is only shown, never stored, so the agent still gets its title from your first prompt.
- A new machine refuses agents until its first copy of the Notebook is complete. The refusal now says `15.3 GB and 42191 items left` instead of `15344870844 bytes and 42191 items left`.
