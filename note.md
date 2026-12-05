`attn machine ls` (experimental, `machines_enabled`, off by default) prints every machine of the home with its CPU, memory, disk, live agents, reach and one health word: ok, busy, strained or unreachable. A machine samples itself only when asked, with no goroutine or timer, so the idle daemon costs the same with the feature on (C11). The strained thresholds come from measurements taken idle, during a cold build of attn, and while memory was starved, on Linux and macOS. The machines tile will read the same `machines_read` request.

```text
MACHINE   HEALTH        WHY                     CPU          MEMORY                   DISK FREE   AGENTS   REACH
oma       ok                                    1.2 of 24    53 GB available of 67    1371 GB     1        here
lin       busy          12.0 of 12 cores busy   12.0 of 12   8.2 GB available of 13   98 GB       1        reachable
lin       unreachable   the bridge is down      —            —                        —           1        unreachable   (after the bridge was cut)
```
