A new worktree of attn builds the daemon from nothing, which takes 5 to 10 minutes on the machines where agents work. The idea under test was to start a worktree from the finished build of `main` instead. That is only allowed if it can never give a wrong program, so this script tries to prove it wrong.

`scripts/warm-view-proof` builds the same source twice, at the same path:

```mermaid
flowchart LR
  base["Finished build of another commit<br/>(read only)"] --> view["Warm view<br/>base + a private layer on top"]
  wt["Worktree with its changes"] -->|"files that differ"| view
  wt -->|"all files"| cold["Empty target folder"]
  view --> a["daemon, tests, generated files"]
  cold --> b["daemon, tests, generated files"]
  a --> same{"the same<br/>byte for byte?"}
  b --> same
```

A warm view lays a private, writable layer over a finished build. The script copies in only the files whose content differs and gives them the present time, so Cargo sees each one as changed. It stops at the first difference.

No difference was found, over five real commits and every kind of change a worktree can hold: edited, staged, untracked, ignored, moved, deleted, reverted, and edited with the old size and time. Two views at once, a disk that filled up, a base replaced during a build and another Rust version also gave the same daemon.

| First daemon build in a new worktree | Warm view | From nothing |
| --- | ---: | ---: |
| ai-sandbox, three pairs | 42 to 56 s | 469 to 561 s |
| oma, six pairs | 27 to 33 s | 303 to 353 s |

The gain depends on a fresh base. Over a base one or two commits behind, the build took 20 to 32 s on oma; from 5 to 20 behind it took 141 to 226 s. All builds were debug builds.

Nothing uses warm views yet. This script stays as the check for the tool that will give worktrees a warm start.
