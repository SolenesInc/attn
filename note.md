A spare Linux machine can now build attn's programs before anyone asks for them. A new program, `buildahead`, watches main and compiles the daemon, the command line tool and the terminal host from each new main it can get to. The finished programs go into the same build store that `make` already uses. Nothing runs it yet. It is made for a landing machine that is idle between landings, so that `make install` on a laptop can copy a program instead of compiling it.

It must never slow down what the machine is there for. Every five seconds it compares how much CPU the whole machine used with how much it used itself. The rest is what others need.

```mermaid
stateDiagram-v2
  Waiting --> Building: main is new, and others used under 1 core for 60 s
  Building --> Waiting: others use 2 cores, or memory or disk runs short
  Building --> Waiting: built, or it did not compile
  note right of Building
    as many compilers as the free
    memory and idle cores carry
  end note
```

This is its log from a trial in a virtual machine. At 17:32:45 five other programs each took a core. Five seconds later every compiler was gone. The programs ended after 100 seconds, and after a quiet minute the build went on from the crates that were already finished, with the main that was newest by then.

```
17:31:48 building main at 39291842d0 with 7 jobs
17:32:50 stopped rust-attnd for x86_64-unknown-linux-gnu after 54 s: others use 4.8 cores, and a build starts after 60 s under 1
17:35:30 building main at c13ada562a with 7 jobs
17:54:07 rust-attnd for x86_64-unknown-linux-gnu is ready after 1105 s
```

The builder skips the commits between two builds, because an install wants the newest. A commit that does not compile is left alone until the next one arrives. A stopped build loses the crates it was compiling at that moment. Pausing instead would have kept their memory, which the other programs may need.

A virtual machine adds one difficulty: its host can take CPU away from it. Linux counts that time in the builder's own use, but not in the machine's. The first version misread it and stopped four builds with nobody else at work. The builder now shares that time out between itself and the others.

Everything it writes stays below one folder, with a limit for the finished programs and one for the rest. `blood/buildahead/README.md` says how to run it as a service.
