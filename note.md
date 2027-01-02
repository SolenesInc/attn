# Run the Mac's PTY upgrade tests in the crates job

The nightly Mac run wanted six Macs at once after `Daemon build`, and GitHub gives us five. In the last four runs the job left over waited 14 to 25 minutes. The steps of `PTY upgrade` now run at the end of `Crates and CLI`, so five jobs remain. No test is dropped, and the order of the steps inside the PTY part is the same.

| | Before | After |
|---|---|---|
| Mac jobs | 7 | 6 |
| Mac jobs wanted at once after Daemon build | 6 | 5 |
| Nightly run | 50.7 min on 2 January, about 46 without that night's recompile (inferred) | 37 to 38 min (estimate) |

- A red crates step does not skip the PTY steps: each has `!cancelled()` and asks only that the setup passed.
- `ATTN_RUST_ATTND_PROFILE` and `ATTN_RUST_CLI_PROFILE` sit on the PTY test step, so the crates' tests see the environment they had.
- The receipts of both parts go up once, as `rust-crates-macos`. A second upload would hold the crates' receipts again.

Agreed with the Orchestrator of the CI plan. The user's standing yes for speedups that keep every test covers it (a-xrqpp0).

## Checks

- The workflow parses, and no job needs one that is gone.
- `scripts/restart-lost-macos-jobs_test.sh`, `scripts/check-release-workflows_test.sh` and `scripts/workflow-eval_test.sh`: ok.
- Not checked: the merged job on a Mac, since no run is started by hand. The night of 3 January shows its time and whether the disk is large enough.
