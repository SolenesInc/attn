# The nightly Mac jobs keep what they compiled for the next night

The Mac jobs run once a night. GitHub's store for saved builds holds 10 GB, and the other jobs save 79 between two nights, so the Mac's builds were always gone and each job compiled everything from nothing. Now a job attaches its build to the nightly run as a file, and the same job of the next night takes it from there. Such files are free for a public repository and do not count towards the 10 GB. Victor chose this over a larger store, which needs a paid GitHub plan.

```mermaid
flowchart LR
  A[Mac job, night 1] -->|"packs what it compiled"| B[(the run of night 1)]
  B -->|"newest run on main"| C[Mac job, night 2]
  C -->|"compiles attn's own crates, packs again"| D[(the run of night 2)]
```

| Mac job | 28 December, from nothing | With a saved build, 25 and 26 December |
| --- | ---: | ---: |
| Native | 32 min | 15 |
| App acceptance | 22 to 26 (26 December) | 7 to 9 |
| Release preflight | 64 | 13 to 16, before it compiled the Rust daemon |
| Crates, both Daemons, Daemon build | 26, 40, 9 | not measured |

These are expectations. The first night after this change still compiles from nothing and keeps its build. The second night shows the gain.

- **What is kept:** the crates of other repositories, cargo's downloads and Go's build cache. attn's own crates are left out, because they change every day. So are test results: each test runs every night.
- **Release preflight** now also finds the libraries of the daemon's release build. The old store never held them.
- **When there is no kept build,** the job says so in a notice and compiles everything, as today. That also happens when a kept build is over 3 GB, because old versions add up. The largest is about 1 GB.
- **Files stay for 7 days,** because a job can go some nights without a Mac.
- **Linux jobs** are unchanged. The Mac's builds no longer push theirs out of the 10 GB.
- **App acceptance started by hand on a Mac** (`app-acceptance-matrix.yml`) now compiles from nothing.

**Checked**

| | Result |
| --- | --- |
| Native's tests and clippy on Linux: packed, folders emptied, taken back, compiled again | only attn's own 15 crates compiled, in both. 984 MB, packed in 6 s and taken in 4 |
| The script with the bash 3.2 of macOS, on a small made-up tree | own crates left out, file times kept, both notices shown |
| The six script tests that read these workflows | pass |
| One reviewer | nothing at P0 or P1 |

**Not yet checked:** a run on GitHub's Macs. The nightly run of 29 December is the first.
