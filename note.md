# Program-mode advance and stop settle first

`w.advance(d)` and `w.stop()` now wait for the daemon before they move its clock or stop it, as they already did in a synctest bubble. A test no longer has to call `w.settle()` first to get its timer armed, and an agent's hook is no longer cut off by the stop.

- Sharded `internal/daemon`, 8 shards: 1,786 passes on the change and on its base.
- Cost: 79 s of the 6,383 s that 1,405 program tests ran (1.2%).
- Crash tests kill the daemon through `testworld.Stack`, so they do not settle.
