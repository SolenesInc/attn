Phase: Following

| date | upstream dev | commits | conflicted files | fork delta | hours to landing | hours waiting for a Mac | red tests the merge caused | upstream-red tests listed | regressions on attn's main | build peak GB | idle CPU | footprint at rest | launch ms | what attn gained |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 2026-12-02 | 40eb4ae5b | 126 | 52 | 340 files, +5156 -1055 | | | 5 | | | 15.30 | 0.01% | 132.9 MiB idle1, 134.6 MiB quiet4 | 478 | |

How each column is measured:

- date: the UTC day the sync started.
- upstream dev: the upstream commit the sync merged.
- commits, conflicted files and fork delta: `scripts/rune-upstream scorecard <upstream dev>`, run before the merge against the fork's `main` the sync started from.
- hours to landing: the hours from the sync's start to the landing of attn's pin.
- hours waiting for a Mac: the hours in which the sync could go no further until a macOS runner or the MacBook was free.
- red tests the merge caused: the tests that failed on the sync branch and pass at upstream dev alone on the same platform.
- upstream-red tests listed: the tests under "Upstream's failing tests" in the fork's `FORK.md` when the pin lands.
- regressions on attn's main: the seeds the Sheriff and review-main planted against this pin, counted by the next sync.
- build peak GB: `peak_anon_GB` from `scripts/rune-build-peak` on oma, at the sync branch's head before the pin moves.
- idle CPU, footprint at rest and launch ms: the app gates on the MacBook at the new pin, run as [Run the app gates on the MacBook from another machine](perf-testing.md#run-the-app-gates-on-the-macbook-from-another-machine) says. Idle CPU and footprint are the medians of `idle1` and `quiet4`, and launch is the median `firstTerminalMs` of `launch`. The first row holds the baseline before its pin, measured at attn `f3e6f5f06`.
- what attn gained: the upstream changes attn now uses and the fork rows the sync dropped, from the sync's digest and its notes.
