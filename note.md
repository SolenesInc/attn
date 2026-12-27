A bot can start other agents to do longer work for it. When one of them stopped and needed something, attn's supervisor looked at its role first: a Pathfinder, an Orchestrator or a Prototyper opened a turn for the user, and only other roles went to the agent that started them. The user of a bot talks to the bot, so an unexplained turn from an agent they never started was noise.

Now everything the supervisor sees of a bot's worker goes to an agent, in every role. A worker is an agent that a bot started, or one further down that chain.

```mermaid
flowchart TD
  S[A worker stops and needs something] --> Q{Is the agent that started it<br/>awake and watching the work?}
  Q -->|yes| A[That agent gets the notice]
  Q -->|no| B[The bot gets the notice]
  A -->|does nothing for 5 minutes| B
```

For example, a bot starts an Orchestrator, and the Orchestrator starts a Builder that stalls. The Orchestrator hears of it first. If it has closed, or does nothing within five minutes, the bot hears of it. The user's queue stays quiet either way.

What a bot's worker is gets decided in one place, a lookup that walks up the chain of who started whom to the nearest bot. The next landings use the same lookup to give workers no tile and no sidebar row.

Agents that no bot started behave as before. A question that a worker opens with `ask` still goes straight to the user; a later landing changes that.
