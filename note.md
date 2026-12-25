# A cancelled automation guard leaves no process behind on a Mac, in the Rust daemon

An automation can have a guard: a shell command that decides whether it runs. When a guard is cancelled, takes over 60 seconds or prints too much, the Rust daemon ends the shell and all that it started.

On a Mac, a process that is being started while its group is killed can escape the kill. The guard killed once, so such a process could go on. It now kills again after the shell has ended, as the other parts of the Rust daemon do. The Rust daemon is in no release.

| Rust job on a Mac | Before | Now |
|---|---|---|
| The test of a cancelled guard | 1,000 s in 2 of 6 runs, else under 1 s | under 1 s expected; the next Mac runs show it |

No new test makes this happen on demand: the kernel's timing decides it, and Linux does not have the fault. The existing test meets it by chance on a Mac.
