Phase: Following

## Pinned syncs

| date | upstream dev | commits | conflicted files | fork delta | hours to landing | hours waiting for a Mac | red tests the merge caused | upstream-red tests listed | regressions on attn's main | build peak GB | idle CPU | footprint at rest | launch ms | what attn gained |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 2026-12-02 | 40eb4ae5b | 126 | 52 | 340 files, +5156 -1055 | 60.5 | ≤ 25.6: from the first dropped macOS job (12-03 10:24Z) to the MacBook's return (12-04 about 12:00Z) | 5 | 3 | 1: `s-pvsahk`, fixed by `s-js6fyd` | 14.90 | 0.01% | 133.4 MiB idle1, 135.0 MiB quiet4 | 464.1 | Upstream's fixes only, such as CJK fallback in inline mono spans (#3248); no new upstream API in use and no fork row dropped |
| 2026-12-23 | 080b6271e | 5846 | 394, none resolved: the small fork replaced `main` | 414 files, +7129 -1621 before; 165 files, +1077 -497 after | 49.0 | 0. GitHub dropped one macOS job, and requeueing it took 2.0 h while other work went on | 0 at the pin | 149 | 2, no seed: animated pictures stood still and tall SVGs were read again and again, both found on main (`s-6e5qsb`) and fixed by `2782004dc8` | 3.08 | 0.01% | 105.6 MiB idle1, 106.1 MiB quiet4 | 266.9 | Upstream's `Markdown::link_targets` and `link_pill` in place of the fork's own; upstream's list, popover, menu and table behaviour; no fork change stays that upstream already had |
| 2026-12-28 | 05f5d0096 | 714 | 106 | 175 files, +1132 -530 before; none of Rune's source after | 10, to the nearest hour | 0. GitHub dropped one macOS job, and other work went on until it ran | 1 | 151 | | 3.39 | 0.01% | 114.0 MiB idle1, 111.9 MiB quiet4 | 434.5 | Upstream's alert title icons, its focus that scrolls what it lands on into view, and wheel scrolling behind an open popover; the memory a window at rest kept now goes back (#13145). Every fork change to Rune's source is dropped: the fork holds only its tests, scripts and patched Luau |

The 2026-12-23 row is the switch to the small fork, not a merge. It started at
01:08Z. Its commits, conflicted files and first fork delta are what a merge would
have met; its second fork delta is the fork the switch put on `main`, and the
fork also holds 87 files of its own. Build peaks up to 2026-12-04 measured
upstream's `rune` unit tests, and later ones measure Rune as attn builds it, so
the two do not compare.

attn's own changes between the 2026-12-23 and 2026-12-28 pins moved its launch
and footprint. Measured beside the 2026-12-28 pin, attn's `main` on the old pin
launched in 522.1 ms, with 112 to 137 MiB in `quiet4`.

The baseline the app gates compare against was measured at attn `f3e6f5f06`, before the first sync: idle CPU 0.01%, footprint at rest 132.9 MiB idle1 and 134.6 MiB quiet4, launch 478 ms.

How each column is measured:

- date: the UTC day the sync started.
- upstream dev: the upstream commit the sync merged.
- commits, conflicted files and fork delta: `scripts/rune-upstream scorecard <upstream dev>`, run before the merge against the fork's `main` the sync started from.
- hours to landing: the hours from the sync's start to the landing of attn's pin.
- hours waiting for a Mac: the hours in which the sync could go no further until a macOS runner or the MacBook was free.
- red tests the merge caused: the tests that failed on the sync branch and pass at upstream dev alone on the same platform.
- upstream-red tests listed: the tests under "Upstream's failing tests" in the fork's `FORK.md` when the pin lands.
- regressions on attn's main: the seeds the Sheriff and review-main planted against this pin, counted by the next sync.
- build peak GB: `peak_anon_GB` from `scripts/rune-build-peak` on oma, at the sync branch's head before the pin moves. From 2026-12-23 on, it builds Rune with the crates and features attn uses.
- idle CPU, footprint at rest and launch ms: the app gates on the MacBook at the new pin, run as [Run the app gates on the MacBook from another machine](perf-testing.md#run-the-app-gates-on-the-macbook-from-another-machine) says. Idle CPU and footprint are the medians of `idle1` and `quiet4`, and launch is the median `firstTerminalMs` of `launch`.
- what attn gained: the upstream changes attn now uses and the fork rows the sync dropped, from the sync's digest and its notes.

## Stopped syncs

A sync the user skipped: its upstream stays unmerged and attn's pin does not
move. Its row closes its `sync-<date>` branch for the next run. It names the
branch's head, what stopped the sync, what the sync measured, with the same
tools as Pinned syncs, and the user's decision.

| date | upstream dev | branch head | what stopped it | measured | decision |
|---|---|---|---|---|---|
| 2026-12-04 | fc3989d7a | afeee99d6 | build peak 24.63 GB, past the 16 GB limit | `peak_anon_GB` on oma, rustc 1.99.1: sync head 24.63, fork `main` 4b5cbea86 15.63, upstream dev alone 23.94. Bisect: upstream 93fd4216e, which drives shared windows from `Runtime<S>`, raised it from 15.67 to 20.15; moving that drain behind a function pointer measured 20.25 at fc3989d7a | Skip and wait for upstream to bring the peak down |

## Limits

None yet. The third sync proposes a limit for each column from the first three
rows of Pinned syncs, and the user sets them here. A sync whose row passes a
limit asks the user whether to keep following upstream.
