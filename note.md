# A landing tests the app while the daemon still builds

A landing that changes both the daemon and the app no longer builds and tests them one after the other. The app's tests have had a folder of their own on each machine since this morning, so nothing forces them to wait for the daemon. They now start first and run beside everything else.

```mermaid
flowchart LR
  subgraph Before
    direction LR
    a1[build attnd] --> a2[build attn] --> a3[daemon's Rust tests] --> a4[build the app] --> a5[run the app's tests]
  end
  subgraph Now
    direction LR
    b1[build attnd] --> b2[build attn] --> b3[daemon's Rust tests]
    b4[build the app] --> b5[run the app's tests]
  end
```

In one gate of 27 December the five steps in the first row took 179, 80, 53, 88 and 43 seconds. The last two now overlap the first three, when the machine has memory for it. Below 24 GB of free memory builds still take turns. The app's build adds about 4 GB to the 11 GB of the daemon's.

A failure in either part fails the landing and prints that part's log. When a gate fails early, or someone stops it with Ctrl-C, both parts stop too. Otherwise the part left behind would keep its folder locked, and the next landing on that machine would wait for it.

The record that each gate writes now also says when every step started, counted from the start of the gate. Durations alone could not show which steps ran at the same time.
