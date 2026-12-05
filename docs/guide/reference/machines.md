# Machine health

Each machine of your home is the home's own computer or an
[outpost](using-outposts.md). The home asks every machine for its vitals at
once and derives one health word for each. You see the answer in the Machines
tile, in a chip in the title bar, on each row of **Settings → Machines**, and
from `attn machine ls`. Nothing samples a machine while nobody asks.

Machine health is experimental and off by default. Turn it on in
**Settings → Experimental → Machine health**, or run
`attn settings set machines_enabled true`. While it is off, the app shows none
of it and `attn machine` refuses and names the setting.

## Watch every machine in the app

Press **⇧⌘M** (**Ctrl+Alt+Shift+M** on Linux), or choose **Open Machines** in
the palette, to open the Machines tile beside the tiles of the current desktop.
If the desktop already has one, the chord goes to it.

- Each machine has a card: its health, why it is not `ok`, a sparkline of its
  busy cores since the tile showed, up to the last minute, its free memory, its
  agents and its reach.
  An unreachable machine keeps its card, with why and its agents.
- Under the cards, one line gives the chosen machine's vitals. Click a card to
  choose it. Until you do, the line shows the machine in the worst health.
- A home with no outposts shows only the vitals line.

While a machine is not `ok`, the title bar shows a chip naming the machine in
the worst health and counting the others that are not `ok`, such as
`oma strained +2`. Click it to open the tile. With every machine `ok`, the chip
goes.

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

- The app asks every 2 seconds while a Machines tile is on screen, in its
  desktop or popped out into its own window, every 10 seconds while only the
  title bar is, and not at all while its window is hidden. An answer that
  changes nothing on screen draws nothing.
- A machine samples itself only while it answers. It averages busy cores since
  its last answer, over at least 250 ms and at most 20 seconds. A machine asked
  every few seconds answers at once. The first answer after 20 seconds without
  one waits 250 ms, and an answer within 250 ms of the last waits out the rest.
- One sample reads a few files under `/proc` on Linux, or asks the kernel on
  macOS, and the free space of two volumes. It starts no process.
- macOS reports memory pressure as a level, not as stall percentages, so its
  `pressure` has `memory_level` and no `cpu`, `memory` or `io`.
