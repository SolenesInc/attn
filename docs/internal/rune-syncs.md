# Rune syncs

Each move of attn's [Rune](rune.md) pin to a newer upstream commit adds a row.

| date | upstream dev | commits | hours to landing | regressions on attn's main | build peak GB | idle CPU | footprint at rest | launch ms | what attn gained |
|---|---|---|---|---|---|---|---|---|---|
| 2026-12-02 | 40eb4ae5b | 126 | 60.5 | 1: `s-pvsahk`, fixed by `s-js6fyd` | 14.90 | 0.01% | 133.4 MiB idle1, 135.0 MiB quiet4 | 464.1 | Upstream's fixes only, such as CJK fallback in inline mono spans (#3248); no new upstream API in use and no fork row dropped |
| 2026-12-23 | 080b6271e | 5846 | 49.0 | 2, no seed: animated pictures stood still and tall SVGs were read again and again, both found on main (`s-6e5qsb`) and fixed by `2782004dc8` | 3.08 | 0.01% | 105.6 MiB idle1, 106.1 MiB quiet4 | 266.9 | Upstream's `Markdown::link_targets` and `link_pill` in place of the fork's own; upstream's list, popover, menu and table behaviour; no fork change stays that upstream already had |
| 2026-12-28 | 05f5d0096 | 714 | 10, to the nearest hour | | 3.39 | 0.01% | 114.0 MiB idle1, 111.9 MiB quiet4 | 434.5 | Upstream's alert title icons, its focus that scrolls what it lands on into view, and wheel scrolling behind an open popover; the memory a window at rest kept now goes back (#13145). Every fork change to Rune's source is dropped: the fork holds only its tests, scripts and patched Luau |

Until 28 December 2026 attn built on a fork of Rune, and each sync merged
upstream into it. The 2026-12-23 row is the switch from a fork that changed 414
of Rune's files to one that changed 165, and the 2026-12-28 row ends with none.
The versions of this file up to `c13ada562a` hold what those merges cost.

Two columns do not compare over all rows. Build peaks up to 2026-12-04 measured
upstream's `rune` unit tests, and later ones measure Rune as attn builds it.
attn's own changes moved launch and footprint between the 2026-12-23 and
2026-12-28 pins: measured beside the 2026-12-28 pin, attn's `main` on the old pin
launched in 522.1 ms, with 112 to 137 MiB in `quiet4`.

How each column is measured:

- date: the UTC day the sync started.
- upstream dev: the upstream commit attn pins.
- commits: the count in the first line of `scripts/rune-upstream`.
- hours to landing: the hours from the sync's start to the landing of the pin.
- regressions on attn's main: the seeds the Sheriff and review-main planted
  against this pin, counted by the next sync.
- build peak GB: `peak_anon_GB` from `scripts/rune-build-peak` on oma.
- idle CPU, footprint at rest and launch ms: the app gates on the MacBook at the
  new pin, run as [Run the app gates on the MacBook from another machine](perf-testing.md#run-the-app-gates-on-the-macbook-from-another-machine)
  says. Idle CPU and footprint are the medians of `idle1` and `quiet4`, and launch
  is the median `firstTerminalMs` of `launch`.
- what attn gained: the upstream changes attn now uses, from the sync's digest
  and its notes.

## Stopped syncs

A sync the user skipped: attn's pin does not move.

| date | upstream dev | what stopped it | measured | decision |
|---|---|---|---|---|
| 2026-12-04 | fc3989d7a | build peak 24.63 GB, past the 16 GB limit | `peak_anon_GB` on oma, rustc 1.99.1: with attn's fork 24.63, upstream dev alone 23.94. Bisect: upstream 93fd4216e, which drives shared windows from `Runtime<S>`, raised it from 15.67 to 20.15; moving that drain behind a function pointer measured 20.25 at fc3989d7a | Skip and wait for upstream to bring the peak down |
