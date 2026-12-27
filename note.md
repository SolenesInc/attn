# The nightly macOS run builds the daemon once instead of four times

Every night, and for each release, GitHub's Macs run attn's full list of tests. In that run four jobs each compiled the same daemon for themselves, and two of them also compiled the module checker. Nothing was shared, because only the Linux jobs had learned to share. Now one job builds the daemon and the others take it.

```mermaid
flowchart LR
  subgraph Before
    direction TB
    d1["Daemons 1: daemon 15, checker 13, tests 34"]
    d2["Daemons 2: daemon 15, checker 13, tests 34"]
    a1["App acceptance: daemon, app, scenarios"]
    p1["PTY upgrade: daemon, tests"]
  end
  subgraph Now
    direction LR
    b["Daemon build: 15"] --> d3["Daemons 1 and 2: tests in two lanes"]
    b --> a2["App acceptance: app, scenarios, module checker tests"]
    b --> p2["PTY upgrade: tests"]
  end
```

| In one nightly run | Before | Now |
| --- | --- | --- |
| Daemon compiled | 4 times | once |
| Module checker compiled for the Go tests | 2 times | not at all: App acceptance builds it for the app anyway |
| Tests in a Daemons job | one batch after another, 34 min | two lanes side by side |
| One Daemons job | 68 min (26 December) | about 25 min, computed from that run's parts |
| Tests that run on a Mac | all | the same |

**Not measured yet.** I started no Mac run for this. The next nightly run shows the real time, and it is also the first time that the module checker's tests run in App acceptance on a Mac. If one of them fails there, look first at the step `Module script check tests`.

**What still keeps the Mac list above 20 minutes.** The daemon alone takes 15 min to compile there, and the native app about as long. Two other pieces of work are on that.

The run before a release now also starts again when `scripts/linux-bundle.sh` changes, which packs the Linux programs that a release takes from it.
