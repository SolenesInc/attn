# Machine health

Each machine of your home is the home's own computer or an
[outpost](using-outposts.md). `attn machine ls` asks every machine for its
vitals at once and prints one line for each, with one health word the home
derives from them. Nothing samples a machine while nobody asks.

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

- A machine samples itself only while it answers. The first answer after 20
  seconds without one measures busy cores over 250 ms before it answers. A
  machine asked more often answers at once, with busy cores averaged since the
  last answer.
- One sample reads a few files under `/proc` on Linux, or asks the kernel on
  macOS, and the free space of two volumes. It starts no process.
- macOS reports memory pressure as a level, not as stall percentages, so its
  `pressure` has `memory_level` and no `cpu`, `memory` or `io`.
- An outpost whose copy of the home's settings does not have Machine health on yet
  answers with a refusal, and reads `unreachable` with that reason until the
  copy arrives.
