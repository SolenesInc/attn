Every run of the landing gate now leaves a record of where its time went.

Agents wait about 20 hours a day for the gate, all together, and `land` only knew the total. Now each run writes one small file into `attn-land-steps` in the clone's common Git folder, which all worktrees of a machine share. The file says which commit and machine it was, whether the gate passed, failed or was stopped, and how many seconds each step took. A gate that fails or is stopped still writes the steps it finished.

This is a run that was stopped after six seconds:

```json
{"commit": "0f17b8a9…", "machine": "ai-sandbox", "startedAt": "2026-12-26T19:58:07Z", "verdict": "stopped",
 "gate": {"seconds": 6, "steps": [{"name": "choose-tests", "seconds": 0}]}}
```

To read them:

```sh
cat "$(git rev-parse --git-common-dir)"/attn-land-steps/*.json
```

```mermaid
flowchart LR
  G[land-gate.sh] --> C[each check:<br/>check-rust, check-native, …]
  G --> L[landing tests]
  L --> B[cargo rust build] --> R[cargo rust run]
  L --> T[go tests]
  G --> S[scenarios on Linux]
  C & B & R & T & S -- name and seconds --> F[(attn-land-steps/<br/>one file per run)]
```

Steps can overlap, so they do not add up to the total: the scenarios and the Go checks run beside the others, and `landing-tests` contains the `go` and `cargo` steps.

Two things in the gate changed so that each part has its own time. It calls `make` once per check instead of once for all of them, in the same order, and still stops at the first failure. And it builds the Cargo tests first and then runs them. Files older than 30 days are deleted.

The times stay on the machine and do not show on this feed. The next step uses them to decide what to make faster, starting with the Rust tests, which run one program after another.
