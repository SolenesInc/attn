# Let the nightly Mac run take 50 minutes

The nightly Mac run (`ci-macos.yml`) keeps every test each night, and `scripts/check-limits` now names it as slow after 50 minutes instead of 20. The user chose this on 1 January 2027 (ask a-q73bqy) and added that 20 minutes is the aim, and was never meant to stop a run. The comment at the top of the file now says so.

No run was ever stopped by this file: `scripts/ci-main-red.sh` only prints a `slow` line for the Sheriff.

| Check | Before | After |
|---|---|---|
| gate | 5 | 5 |
| ci.yml | 20 | 20 |
| nightly.yml | 20 | 20 |
| ci-macos.yml | 20 | 50 |

The 50 rests on two runs of 31 December: 46 minutes for the nightly run 52880986228, and 39 for run 52908270040 by hand.

## Checks

- `bash scripts/ci-main-red_test.sh`: ok.
