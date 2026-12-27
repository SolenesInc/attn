# Outpost tests on a Mac no longer wait in line for macOS to check copies of attnd

Landings from a Mac kept failing on an outpost test, each time a different one, with "still awaiting outposts_updated after 1m0s". Each of those tests passes when it runs alone. This removes the cause and makes the tests much faster on a Mac. Only the Go test harness changes.

## What happened

macOS checks each new program file before its first start, one file at a time for the whole machine. Every test with an outpost put its own copy of the debug `attnd` there, a file of 393 MB, and each copy held that line for about 10 s.

```mermaid
flowchart LR
  a["attnd copy, test 1"] --> b["attnd copy, test 2"] --> c["attnd copies, tests 3 to 6"] --> d["the small Notebook sync program of test 7"]
```

Test 7 had its own `attnd` through already. Its next program was small, but it stood behind six copies, about 60 s, and a test waits 60 s for its outpost. The system log shows this line in both landings that failed today.

## What changed

On a Mac, the outpost's install folder now holds a symlink to the `attnd` that the test process already runs. macOS has checked that file.

| `attnd` in the outpost's folder | first start |
|---|---|
| a copy (before) | 8.8 to 11.6 s |
| a hard link | 4.5 to 5.3 s |
| a symlink (now) | 0.03 to 0.04 s |

Hard links were tried before and removed in `5318948ed4`: macOS killed daemons that were starting from the shared file. Linux keeps its copies, because it has no such check.

## Before and after

The gate's five groups of outpost tests beside each other on one Mac, three rounds each, taking turns:

| round | before | after |
|---|---|---|
| 1 | 243 s, 1 failed | 95 s, 0 failed |
| 2 | 222 s, 0 failed | 49 s, 0 failed |
| 3 | 137 s, 0 failed | 43 s, 0 failed |

Tests that update an outpost still replace its `attnd`: the update puts the new file in the place of the symlink and never writes to the shared one. Nine named install and update tests pass on the Mac. Three more skip themselves there. No time limit, retry or assertion changed.
