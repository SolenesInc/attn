The Rust tests after a landing now run in three CI jobs side by side instead of one after another. The longest should take about 8 minutes. The one job took 18.

```mermaid
flowchart LR
  subgraph before["before: one job, 1,074 s"]
    A[setup 140 s] --> B[clippy 166 s] --> C[compile the tests 338 s] --> D[run them 285 s]
  end
  subgraph after["after: three jobs"]
    L[lint: setup, clippy]
    T[attnd: setup, compile and run its tests]
    O[others: setup, compile and run the other crates' tests]
  end
```

The tests of `attnd` have a job of their own because compiling its test program alone takes about 270 seconds. Everything else in `rust/` compiles in about a minute.

The test programs now use 16 threads. Most of their time goes to the plays of `attn-chats`, which start a small daemon, send it something and wait to see that nothing more happens. On four cores they took 203 seconds with 4 threads and 79 with 16, and all 172 passed both times. This also applies to the nightly Mac job, where the plays take half of the test time. I did not measure it there.

Every test and every check still runs once: the three jobs together select the same packages as before, and the feature check guarantees that a part of the workspace compiles with the same features as the whole. The first run fills three new caches and is slower. The times of real runs go on the seed `s-sbxwnz`.
