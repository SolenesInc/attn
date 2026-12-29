An agent that works in silence no longer turns "stuck" because of an old message from its terminal.

attn learns what an agent does from several sources. One is the PTY host, a separate process that runs the agent's terminal and tells the daemon what the program in it says of itself, such as "idle" or "working". The host reads that state first and sends it a moment later. In between, a newer state can go out. The daemon used to believe whatever arrived last, so an old "idle" could replace "working". Nothing corrected it while the agent worked without a sound, and after about 90 seconds of silence attn showed the agent as stuck.

Look at the last two messages: the "idle" that arrives last was read first.

```mermaid
sequenceDiagram
    participant A as Agent's program
    participant H as PTY host
    participant D as Daemon
    A->>H: idle
    H->>H: reads "idle" at 10:00:00.0
    A->>H: working
    H->>D: working, read at 10:00:00.2
    H->>D: idle, read at 10:00:00.0
    Note over D: Before: idle wins, then "stuck"
    Note over D: Now: idle is older than 10:00:00.2, so it is dropped
```

Each report already carried the time at which it was read. The daemon now remembers the time of the newest one that it recorded, and drops a report that was read earlier. Reports with the same time are all kept, because one read can give several.

It does so separately for the two kinds of report. One kind is what the program says of itself. The other is a "heartbeat", which the host derives from the terminal's title or the shell's prompt marks. When both come in one burst of output, the host sends the heartbeat last but gives it the earlier time, so comparing the two kinds with each other would drop a report that counts.

The rule sits in the daemon and not in the host, because a host keeps running when attn is updated. So terminals that are already open get the repair too.

The same could happen while the daemon restarts. It reads each terminal's state and records it a little later, when the terminal may already have said something newer. That read now follows the same rule. A question that an agent had open before the restart also no longer comes back when the agent got its answer in the meantime.

One limit stays: the rule compares clock times, so if the machine's clock is set back, reports from the PTY host look old until the clock has caught up.
