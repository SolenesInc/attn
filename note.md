On Linux, one runaway build or test in an agent can no longer take the whole machine with it, when **Limit the memory of agents** is on. The setting is experimental and off by default.

Without limits, a program that grows without end fills the machine, and the kernel then ends whatever it likes: the ssh agent, git, parts of the desktop. With the setting on, the kernel ends the program that grew, and the agent that started it reads the failed command and goes on.

```mermaid
flowchart TB
  M["The machine's memory"] --> R["10%, at least 2 GB: kept for the system and you"]
  M --> S["The rest: all agents together"]
  S --> A["Agent A: 75% of the machine, or agent_memory_limit"]
  S --> B["Agent B: the same limit"]
  A --> C["Claude Code"]
  A --> D["the tests it runs: these grow, so these are ended"]
```

A real case, with the limit set to 400 MB. An agent starts a script that never stops allocating, and attn's daemon restarts in between:

```
$ attn settings set agent_memory_limit 400MB
$ attn settings set agent_memory_limits_enabled true
# in agent A
$ python3 grow.py; echo $?
Killed
137
# agents A and B both still answer
```

attn puts each agent in a systemd scope of its own, a group of processes the kernel counts and limits together. It does that just after the agent starts, and again for every running agent when the daemon starts, so an agent from before the setting was on gets the limit too. A changed value reaches running agents at once, and `off` lifts the limit. Programs the agent starts later are born in its group. Your own terminals in attn are never limited.

When the whole machine runs out of memory, the kernel now also ends agents' programs before yours.

What it does not do yet: attn does not tell you that a program hit the limit, an agent cannot get an exception of its own, and Macs and Linux machines without a systemd user session have no limits. Those come in the next two landings.
