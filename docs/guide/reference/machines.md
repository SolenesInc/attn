# Machine health

Each machine of your home is the home's own computer or an
[outpost](using-outposts.md). `attn machine ls` asks every machine for its
vitals at once and prints one line for each, with one health word the home
derives from them. `attn machine ps` lists one machine's processes, grouped
by the agent they descend from. Nothing samples a machine while nobody asks.

Machine health is experimental and off by default. Turn it on in
**Settings → Experimental → Machine health**, or run
`attn settings set machines_enabled true`. While it is off, `attn machine`
refuses and names the setting.

## Read every machine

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
| DISK FREE | Free space on the fuller of two volumes: the one that holds the projects folder (`projects_directory`) and the one that holds attn's data folder. |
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
agent runs shows under that agent. Each group's line totals every process of
it that the filter keeps, and the rows under it are the ones among the
`--limit` (20 by default) that use the most CPU, or memory with
`--sort memory`.

`--filter` keeps a process whose name, command line or owner's name holds the
text, ignoring case, so `--filter fix-wire` lists everything that session
started. CPU is busy cores averaged over the window the last line names.
MEMORY is resident memory.

On macOS, a process of another user, such as root, shows its short name as
its command and `0.0` and `0 MB` as its CPU and memory, because macOS
answers those only to the process's own user or to root. attn reads what the daemon's own user can
read.

`attn machine ps` sends no signal. Stop a process of your own from your
shell.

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

## Costs and limits

- A machine samples itself only while it answers. `machine ls` averages busy
  cores since its last answer, over at least 250 ms and at most 20 seconds. A
  machine asked every few seconds answers at once. The first answer after 20
  seconds without one waits 250 ms, and an `ls` within 250 ms of the last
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
