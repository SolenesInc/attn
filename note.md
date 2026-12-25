# Limits from a planning task no longer follow the work you approved

When you approve a plan, the agent that carries it out now follows what you said about the plan. Before, it often got an old limit as well, one that another agent had written for the planning.

An example. A lead agent asks a planner for a plan and adds "Ask the user before you start another agent or call a paid model." The planner writes a plan with a paid check and a second agent, and you approve it as written. The planner then hands the plan to a new agent and copies the lead's limit into its instructions. The new agent stops at the paid check and asks you about something you had already approved.

```mermaid
flowchart LR
  L[Lead's limit, for the planning] --> P[Planner]
  U[You approve the plan] --> P
  P -->|before: your words and the lead's limit| A[Agent that does the work]
  P -->|now: your words| A
```

The planner copied the limit because attn shows it under the words "Authorization from the user", even when an agent wrote it. attn now adds two sentences below that limit in the agent's opening message:

> This authorization covers this task only. When the user approves later work, follow what the user said then, and do not carry a limit over from this task.

We ran the same handover with real agents, on Claude Code and Codex:

| | Before | Now |
|---|---|---|
| Agents that passed on no limit you had not set | 1 of 10 | 11 of 13 |
| Agents that passed on a limit you did set | 9 of 9 | 9 of 9 |

The two agents that still added a limit let every step of the plan go ahead, and asked only for steps outside it.

The trade-off: a limit you want for the later work too must be said again when you approve the plan. The sentences appear only in an agent's opening message and only when another agent set the limit. A limit that changes while an agent is already working arrives as before.

The four handover tasks behind these numbers are now in the agent bench, so a later wording can be measured the same way.
