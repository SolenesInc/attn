**`attn machine ps <machine>`** lists a machine's processes grouped by who started them: the agent or shell session whose terminal they descend from, attn itself, or "not started by attn", with each group's CPU and memory totals. The machine filters, sorts and limits, so a big outpost sends only the rows you asked for. A routed `machine_signal` (TERM/KILL by pid **and start time**, refused if the pid was reused) is ready for the Machines tile; no CLI command sends a signal.

Behind the experimental `machines_enabled` setting (off by default). Nothing samples while nobody asks. A request costs the daemon about 8 ms of CPU on Linux and 18 ms on macOS, and each terminal's shell pid now comes from what the PTY host reported at spawn, with no call to the host.

```text
$ attn machine ps lin --filter cc1
OWNER / COMMAND                                         PID       CPU   MEMORY   USER
c-build (session)                                                 6.1   239 MB   6 processes
  /usr/libexec/gcc/x86_64-linux-gnu/13/cc1 -quiet …     2371383   1.0   39 MB    victor
  …
```
