# Machine health

Each machine of your home is the home's own computer or an
[outpost](using-outposts.md). The home asks every machine for its vitals at
once and derives one health word for each. You see the answer in the Machines
tile, in the title bar's Machines button, on each row of **Settings → Machines**, and
from `attn machine ls`. The tile draws the last hour of every machine, agent by
agent, and lists what runs on all of them. `attn machine ps` lists one machine's
processes, grouped by the agent they descend from. The tile can stop a process.

## Watch every machine in the app

Press **⇧⌘M** (**Ctrl+Alt+Shift+M** on Linux), or choose **Open Machines** in
the palette, to open the Machines tile beside the tiles of the current desktop.
If the desktop already has one, the chord goes to it.

The top of the tile is a river for each machine, on one time axis. Time runs
left to right and ends now.

- A river's full height is the machine: all its cores, or all its memory. Each
  stream is one agent, as thick as what it used, and **Everything else** is
  attn, terminals and programs no agent started. The empty part is free.
- Agents that work together, one having delegated to the other, share a color.
  Five groups have one, first those that used the most, and each keeps its color
  while it stays busy. Every other agent is gray. The names over the river say
  which color is whose; click one to show only that work.
- The heading of each machine says what it uses now and what is free, and shows
  its health when that is not `ok`. An unreachable machine keeps its river as
  last read, with why. Click the heading to show only that machine, with its
  memory, its fullest disk, its agents and its system. **Show all**, or **Esc**,
  goes back.
- Hover over a river to read any moment: the headings and names say what each
  used then. Drag it, or press **←** **→** while the filter is empty, to go
  back up to an hour. **Back to now** returns.
- Click a stream, or its name, to choose the agent in the list below.

Below the river, or beside it in a wide tile, one list shows what runs on every
machine, the busiest first.

- Each agent leads with its color and shows its machine, then its three busiest
  processes. `+ N more` lists the rest, up to 50. attn itself, each terminal,
  and the programs attn did not start have groups too.
- Click a row, or choose it with **↑** **↓**, to unfold it. A process unfolds
  its whole command line, its PID, its user and how long ago it started, all
  selectable, with **Copy command** and **Stop**. An agent unfolds what it is
  doing, its state, harness and role, the agent the work started from, and
  **Go to agent**.
- While attn [limits the memory of agents](#limit-the-memory-of-agents), a bar
  under each agent's memory shows its share of the machine's memory, with a tick
  at its limit. The bar turns to the warning color from 90% of the limit on. The
  tick has the accent color when the agent has a limit of its own.
- The groups change places at most every 10 seconds, and never while the
  pointer is on them or a row is chosen, so nothing moves while you read or
  aim. A new sort or filter orders them again at once.

### Find and stop a process

The tile's filter holds the keyboard while the tile does, so typing filters at
once: each keystroke asks every machine again, and each keeps the processes
whose name, command line or owner's name holds the text. The streams of agents
with none step back. Because letters filter, every other command in the tile is
a chord.

| Keys | What they do |
| --- | --- |
| Type | Filter the processes. **Esc** clears the filter, then lets go of the chosen row, then shows every machine again, then returns to now. |
| **↑** **↓** | Choose a row: a group or a process. |
| **←** **→** | Go back and forward in time, while the filter is empty. |
| **↩** | Go to the agent that owns the chosen row. |
| **⌘⌫** (**Ctrl+Shift+Backspace** on Linux) | Send the chosen process TERM. Press it again to send KILL. |
| **⌥S** (**Ctrl+Shift+S** on Linux) | Show CPU or memory, in the river and in the list, as the **CPU** and **Memory** switch beside the filter does. |
| **⌥R** (**Ctrl+Alt+Shift+R** on Linux) | Choose where new delegations go from the **New delegations →** menu at the tile's foot. A machine's card also has **Send new agents here**. Both show once the home has an outpost. See [Run agents on an outpost](using-outposts.md#run-agents-on-an-outpost). |

Hover over a process to show a stop icon at the row's end: clicking it chooses
the process and sends TERM. **Stop** in a chosen process does the same and then
turns to **Force kill**, which sends KILL. The row says which signal went out.

Attn finds the process by its pid and its start time, so a pid the machine has
since given to another process is never signalled. When the machine refuses
the signal, such as for a process of another user, the row shows its words.
attn signals only what the daemon's own user can, and no CLI command sends a
signal.

The title bar's Machines button, beside the garden, draws one bar for each
machine, in the tile's order. A machine that is `ok` is a dim bar; a machine
that is `busy`, `strained` or `unreachable` fills its bar with that health's
color. With more than five machines it draws the five in the worst health. Hover
over the button, or move the keyboard focus to it, to see a card that lists each
machine that is not `ok`, worst first. Click it to open the tile.

**Settings → Machines** shows each machine's health and why beside its
connection state.

## Read every machine from the shell

```sh
attn machine ls
attn machine ls --json
```

```text
MACHINE   HEALTH        WHY                     CPU          MEMORY                   DISK FREE   AGENTS          REACH
oma       busy          21.3 of 24 cores busy   21.3 of 24   38 GB available of 67    1792 GB     9 (3 working)   here
mac       ok                                    1.6 of 10    9.3 GB available of 34   203 GB      2               reachable
sandbox   unreachable   the bridge is down      —            —                        —           1               unreachable
```

| Column | What it shows |
| --- | --- |
| MACHINE | The machine's name. The home's own machine comes first, then the outposts by name. |
| HEALTH | `ok`, `busy`, `strained` or `unreachable`. |
| WHY | Why the health is not `ok`. |
| CPU | Busy cores of the machine's cores. |
| MEMORY | Memory available of the machine's memory, in GB. |
| DISK FREE | Free space on the fuller of two volumes: the one that holds the machine's own projects folder (`projects_directory`) and the one that holds attn's data folder. |
| AGENTS | The machine's live agents and shells, and how many of them are working. |
| REACH | `here` for the home's own machine. For an outpost, the bridge: `reachable`, `connecting` or `unreachable`. |

`--json` prints each machine's whole reading: its capacity (cores, memory, OS
and architecture), its vitals (busy cores and the span they average over, the
1-minute load, available memory, pressure, and each volume's free and total
space), and its health, reach and agents.

## List a machine's processes

```sh
attn machine ps oma
attn machine ps oma --filter cargo --sort memory --limit 10
attn machine ps oma --json
```

```text
$ attn machine ps oma --limit 3
OWNER / COMMAND                                         PID       CPU   MEMORY   USER
fix-wire (session)                                                6.1   239 MB   14 processes
  /usr/libexec/gcc/x86_64-linux-gnu/13/cc1 -quiet …     2371383   1.0   39 MB    victor
  (ended since the last reading)                                  3.2
attn                                                              0.0   60 MB    2 processes
  /home/victor/.local/bin/attnd daemon                  72141     0.0   53 MB    victor
not started by attn                                               0.2   3.0 GB   1 process
  /usr/lib/firefox/firefox                              1204      0.2   3.0 GB   victor
3 of 640 processes. CPU is busy cores over the last 2.0 s.
```

`attn machine ps` asks one machine for its processes and groups them by
owner: the agent or shell session whose terminal a process descends from, a
terminal that no session shows, attn itself (its daemon and its terminal
host), or **not started by attn**. A build an
agent runs shows under that agent. Each group's line counts every process of
it that the filter keeps and totals the CPU and memory of those the machine
could read. A build is mostly processes that start and end between two
readings, such as compiler runs. Their CPU counts in the total of the group
that started them, and `(ended since the last reading)` shows how much of the
total it is. A filter that keeps only some of a group's processes leaves it
out. The rows under it are the ones among the `--limit` (20 by
default) that use the most CPU, or memory with `--sort memory`.

`--filter` keeps a process whose name, command line or owner's name holds the
text, ignoring case, so `--filter fix-wire` lists everything that session
started. CPU is busy cores averaged over the window shown on the last line.
MEMORY is resident memory on Linux, and the footprint on macOS, which also counts
compressed memory. For an agent with a
[memory limit](#limit-the-memory-of-agents), it also shows the limit, such as
`3.1 GB of 48 GB`, and a `+` when the agent has a limit of its own.

On macOS, a process of another user, such as root, shows its short name as
its command and `—` as its CPU and memory, because macOS answers those only
to the process's own user or to root. `--json` leaves out its `cpu_cores` and
`memory`. Sorted by CPU or memory, such processes come last.

`attn machine ps` sends no signal. Stop a process from the Machines tile, or
one of your own from your shell.

## Health

The home derives one word for each machine from what the machine answered. The
first rule that matches decides.

| Health | When |
| --- | --- |
| unreachable | The bridge to the outpost is not connected, or the machine did not answer within 3 seconds. The machine keeps its agent count. |
| strained | Work waits: on macOS, the kernel reports memory pressure `warn` or `critical`. On Linux, memory stalls (PSI "some", 10-second average) reach 5%, disk stalls reach 20%, or less than 5% of memory is available. On any machine, a watched volume has less than 10 GB free. |
| busy | At least 80% of the machine's cores are busy and nothing waits. |
| ok | None of the above. |

Memory shows what is available, not what is used, because a healthy Linux
machine keeps its page cache full. Pressure decides `strained` instead of load,
because a load of 24 on 24 cores can be a machine working at capacity with
nothing waiting.

## Limit the memory of agents

A build or test that grows without end can fill a machine's memory, and Linux
may then end other programs first, such as your editor or ssh. With **Memory
limits for agents** in **Settings → Experimental**, or
`agent_memory_limits_enabled`, attn limits the memory of each agent and of all
agents together. When an agent reaches its own limit, Linux ends the largest
program inside that agent, and the agent goes on. When all agents together reach
their limit, Linux ends the largest program among all of them, which can belong to
an agent within its own limit.

The feature is experimental and off by default.

Linux enforces the limits at once where it has cgroup v2 and a systemd user
manager. On other machines, such as most containers, attn enforces them itself:

- Every 10 seconds, attn ends the largest programs of an agent over its limit until
  the agent is within it. It never ends the agent itself. A program can use more
  than the limit until then.
- If a program fills the whole machine within those 10 seconds, Linux ends it
  first, and the agent gets no message from attn.
- In a container with a memory limit, the machine's memory is that limit.

| Limit | Default | Setting |
| --- | --- | --- |
| One agent, with everything it runs | 75% of the machine's memory, and never more than all agents together | `agent_memory_limit`, one value for each machine |
| All agents on the machine together | The machine's memory less a reserve for the system: 10%, and at least 2 GB. On a machine with less than 4 GB, half of its memory | none |

`agent_memory_limit` takes a percentage such as `75%`, a size such as `12GB`, or
`off`, which leaves that machine without either limit. To set it for an outpost,
run the command on that outpost:

```sh
attn settings set agent_memory_limit 12GB
```

A change applies to running agents at once, and so does turning the feature off.

After Linux or attn ends a program, attn sends the agent a message with what ended and
why, so that the agent can use less memory or ask you for more. Programs that end
one soon after the other go into one message.

### What the limits cover

- An agent's limit covers the agent and everything it starts, such as builds,
  tests and servers. It does not cover work that the agent hands to another
  service, such as a build in Docker, which runs inside Docker's own service.
- A shell terminal that an agent opens has a limit of its own, the same size as an
  agent's. When Linux ends a program there, attn tells the agent that opened the
  terminal. The terminal counts toward the limit of all agents together, and keeps
  its limit after that agent closes.
- A shell terminal that you open has no limit, even when an agent types into it.
- The agents of a profile that run on one shared server, such as the Codex
  app-server, share one limit.
- Where Linux enforces the limits, an agent can also use up to 1 GB of swap, files
  in a memory disk such as `/dev/shm` count until they are deleted, and memory that
  an agent held before it got its limit does not count. Where attn does, it counts
  only what the agent's programs hold in memory now.
- While the feature is on, Linux also ends agents' programs before yours when the
  whole machine runs out of memory. This works on every Linux machine.

### Allow one agent more memory

When one agent's work cannot run within the limit, allow that agent more until it
closes:

```sh
attn session memory <session> 60GB
attn session memory <session> --clear
```

The limit is a size or a percentage of the machine's memory, up to the limit of
all agents together. It applies at once, and stays when the agent reloads or attn
restarts. For an agent on an unreachable outpost, it applies once the outpost
reconnects. attn tells an agent that needs more to ask you first, but does not check
that you agreed.

A terminal that an agent opened can have a limit of its own in the same way. Run
the command with the terminal's session id.

To return the agent to the normal limit, use `--clear`. A lower limit can end a
program that uses more than it. When agents share a server, the server has the
highest of their limits and the normal limit.

## Costs and limits

- The app asks every 2 seconds while a Machines tile is on screen, in its
  desktop or popped out into its own window, every 10 seconds while only the
  title bar is, and not at all while its window is hidden. Each machine's answer
  moves its river on and draws the tile once; nothing moves in between. An
  answer draws nothing where it changes nothing on screen: beside the title
  bar's button, or while the river stands in the past.
- Each machine also records its own load every 10 seconds: its busy cores and
  used memory, and the part of each agent. It keeps the last hour in memory, so a
  restart of its daemon starts the hour again. One recording costs about 20 ms of
  CPU, 0.2% of one core. The tile reads the hour once when it opens and then only
  what is new.
- Everything else a machine samples only when asked. Its vitals average busy
  cores since its last answer, over at least 250 ms and at most 20 seconds. A
  machine asked every few seconds answers at once. The first answer after 20
  seconds without one waits 250 ms, and an answer within 250 ms of the last
  waits out the rest.
- One sample reads a few files under `/proc` on Linux, or asks the kernel on
  macOS, and the free space of two volumes. It starts no process.
- macOS reports memory pressure as a level, not as stall percentages, so its
  `pressure` has `memory_level` and no `cpu`, `memory` or `io`.
- `machine ps` measures its window the same way, but a list within 250 ms of
  the last, as while a filter is typed, answers at once with the last window's
  CPU. It reads each process's files under `/proc` on Linux, or asks the
  kernel about each process on macOS, which costs the machine's daemon about
  8 ms of CPU on a Linux machine with 600 processes and 18 ms on a Mac with
  740.
- The CPU of a process that ended counts once the process that started it has
  waited for it. A process whose parent ended first counts under **not started
  by attn**, or is missed.
