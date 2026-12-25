# One dead network folder no longer stops the Rust daemon

attn's daemon is being rewritten in Rust. It is not in any app or release yet, and nine agents are converting features onto its shared base right now. A second review of that base found faults that every feature would have inherited. This closes seven of them.

The worst one: the daemon started a program while holding a lock that every other start needs, and the new process entered its folder under that lock. If the folder lay on a network disk that had stopped answering, nothing else could start: no git, no terminal, no agent.

```mermaid
sequenceDiagram
  participant D as Daemon
  participant L as Launcher (attnd itself)
  participant P as Program
  Note over D: before: the lock was held until the folder was entered
  D->>L: start in / under the lock
  Note over D: lock free
  L->>L: enter the program's folder (may hang here, alone)
  L->>P: become the program
  L-->>D: or report why it could not
```

On a file system that was frozen on purpose, with one start given 1 second and the next given 2:

| | start in the frozen folder | another start |
|---|---|---|
| before | did not start within 1s | did not start within 2s |
| now | did not start within 1s | started |

The others, by what goes better:

- A program that is handed open files gets all of them, and a missing program is reported as missing. The daemon's own pipe could land on the same number and be overwritten.
- A file that the disk refuses only at its close is reported as an error, so it does not replace the good one.
- A command for a terminal waits for keystrokes that were sent and not yet answered.
- Polling a file on a dead disk no longer collects abandoned looks, slows the healthy ones for good, or starts threads without a limit.
- An event is told exactly once to each listener, and wakes its readers, also when whoever published it is cancelled midway.
- A process group whose start was given up is killed a second time after its leader ended. On a Mac, a process that is just being forked can escape the first kill.

The review also asked for a code on refusals across profiles. Go sends none there, so the Rust was already right and stays as it was.

One limit remains on a Mac: when another build has replaced the daemon's file while it runs, the daemon cannot use itself as the launcher. It then looks at the folder and the program before it takes the lock, which leaves only the moment between the look and the start.
