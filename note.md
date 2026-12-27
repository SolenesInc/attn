# One edit in the daemon no longer costs three minutes when it touches the wrong thing

Almost every task in attn's daemon holds the same large object, `Daemon`. Rust only
lets a task move between threads after the compiler has proved that all it holds may
move too. For `Daemon` the compiler threw that proof away and made it again for each
task, about 9 ms at a time and thousands of times per build.

`Daemon` now states once that threads may share it.

| Compiling the daemon, debug build | Before | After |
|---|---|---|
| After an edit in the daemon, mean of 8 | 82 s | 44 s |
| The slowest of those edits | 172 s | 44 s |
| After an edit in a crate below it, mean of 10 | 201 s | 161 s |
| The daemon's own crate from nothing, quiet machine | 196 s | 136 s |

The edits are nine real landings, applied and taken back again, on a Linux machine
that other work shared. 15 of the 18 got faster. One tied, and two were 10 and 15 s
slower while the machine was busier than for their partner. The last row is one run
each on another, quiet machine.

```mermaid
flowchart LR
  subgraph Before
    t1[each task] --> d1[Daemon] --> f1[all it holds, again for each task]
  end
  subgraph Now
    t2[each task] --> d2[Daemon: may be shared]
    d2 -. checked once per field .-> f2[all it holds]
  end
```

The statement is an `unsafe impl`, which Rust would believe unchecked. So the struct
sits in a small macro, `shared_between_threads!`, that makes the compiler check each
field once. A new field that threads cannot share, such as a `Cell`, still fails to
compile, and the error points at that field. You add fields as before.

One more line came with it. The types of the HTTP client used to be proved from
`Daemon`, near the top. Now the compiler first meets them deep inside a task, past its
default limit of 128 steps, so the daemon allows 256, as the app does.

Nothing changes while attn runs. The compiler needs as much memory as before.
