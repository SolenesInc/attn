# Memory limits

attn limits the memory that each agent can use with everything it runs, and the memory that all agents on a machine use together. A build or test that grows without end is then ended alone, and its agent and the rest of the machine go on.

- **People:** in **Settings → Experimental**, or with `attn settings set`, people turn on `agent_memory_limits_enabled` for the home and its outposts, and set `agent_memory_limit` for one machine.
- **Agents:** agents reach the same settings with `attn settings set`.
- **One agent:** `attn session memory <session> <limit>` and `--clear` give one agent a limit of its own until it closes.
- **What shows:** the Machines tile draws a meter with a tick at the limit under each agent's memory. `attn machine ps` shows `<used> of <limit>`, with a `+` for an agent that has its own.
- **Message:** after Linux or attn ends a program, each agent that the limit covers reads one inbox message from attn, and so does the agent that opened the terminal where it ran.
- **Triggers:** attn limits an agent right after it starts, and when a daemon starts, the agents that already run.

## Differs

- **Who enforces:** with a systemd user manager and cgroup v2, Linux ends a program at once. On other machines, attn ends the largest programs of an agent over its limit at each 10-second machine reading, never its harness, and the message starts with "attn ended". On every Linux machine, while the feature is on, the kernel ends programs of agents before the user's when the whole machine runs out of memory.
- **Shells:** a terminal that an agent opens with `attn terminal open`, or opens from such a terminal, has a limit of its own, which stays after the agent closes. A hit there goes to the agent that opened it. A terminal that the user opens or splits has no limit, and neither has one that they open from it.
- **Shared servers:** the agents of a profile that run on one Codex, OpenCode or Attnx server share that server's limit.
- **Instances:** the agents of a named instance are in a slice of their own inside the production instance's slice, so the limit for all production agents covers them too.
- **Memory from before:** memory that an agent held before attn limited it does not count until the agent frees it and takes it again.

## Traps

- Set `agent_memory_limit` to at most 500MB before a check makes a program grow. With the default, the program takes three quarters of the machine first.
- Swap adds up to 1 GB to a limit, so a program must grow past the limit and 1 GB before Linux ends it.
- To get a daemon without systemd, start it with an `XDG_RUNTIME_DIR` that has no `bus`, as `without_systemd` does in the checks. `DBUS_SESSION_BUS_ADDRESS` does not reach the daemon.
- Where attn enforces the limits, a program must grow slowly in a check. A fast one fills the machine before the next reading.
- The checks need a daemon only, not the app. The outpost's are in `outposts.drive`.
- A process that an agent started and that outlived its parent before the limits were turned on stays outside them, because nothing says whose it is.
- Files in `/dev/shm` count against the agent that wrote them until they are deleted.
