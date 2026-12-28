The macOS nightly should stop failing on tests that install attn on another machine, and its two test jobs should take about 6 minutes less each.

On 28 December five such tests failed on GitHub's Mac. The product was fine: the Mac was overloaded. Since 27 December the job had run two lanes of tests at once, on the wrong assumption that each lane keeps one processor core busy. The tests of `cmd/attnd` already run three at a time, so six ran at once on three cores. Each of them copies and sends the whole `attnd`, which is 566 MB on a Mac, and the Mac has 7 GB of memory.

```mermaid
flowchart LR
  subgraph before [Before]
    A1[Lane 1: half of cmd/attnd, then half of the daemon tests]
    A2[Lane 2: half of cmd/attnd, then half of the daemon tests]
  end
  subgraph after [After]
    B1[Lane 1: all of cmd/attnd, then daemon tests]
    B2[Lane 2: daemon tests]
  end
```

| | Before | After |
| --- | ---: | ---: |
| `cmd/attnd` tests at once | 6 | 3 |
| Size of `attnd` on a Mac | 566 MB | 300 MB |
| 13 of these tests in a small Mac VM (3 cores, 5 GB) | failed 3 of 3 runs | passed 5 of 5 |
| Tests of one Mac job | 28 min | about 22 min (computed) |

Every test still runs once, and no time limit changed. GitHub's own Mac has not run this yet: the next nightly does. A crash report from `attnd` in a Mac test may now lack function names, as on Linux.
