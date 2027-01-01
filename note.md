An agent on Linux can restart attn from its shell, for example to install a new build, without taking attn into its own memory limit. This matters only with **Limit the memory of agents** on, which is experimental and off by default.

A program starts in the group of processes of the one that started it. So when an agent restarted attn, the new daemon landed in that agent's group, and so did every terminal the user opened afterwards. A runaway build of that agent then counted the user's programs too, and Linux could end attn itself.

Now the daemon looks at its own group before it starts anything else. When that group belongs to one of its agents, it moves to a group of its own, without a limit:

```mermaid
flowchart LR
  A["Agent's shell: attn daemon stop, attn daemon ensure"] --> D["New daemon, in the agent's group"]
  D -->|moves itself first| O["A group of its own, no limit"]
  O --> H["Terminal host"] --> T["The user's terminals"]
  A -.->|stays| L["The agent's group, with its limit"]
```

The daemon also goes back to the place it had in the order in which Linux ends programs when memory runs out. Each daemon writes that value down for the next one, because it cannot be read from the agent's processes.

One boundary remains. On a machine without lingering, where systemd ends a user's services at the last logout, a daemon that an agent restarted now ends at that logout too if nothing else of the login still runs. attn cannot move itself back into a login session.
