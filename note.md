## Summary

Fixes bug `49fdefc` (from review of `de132f6db7` / `s-p2sppn`):

- When a `when = "always"` module program crashes repeatedly at the home and `Supervisor` parks it in `Phase::Parked`, `notify_program_parked` (`rust/attnd/modules/src/module_programs.rs`) now extracts and ends all outpost `on_call` entries for that program via `stop_on_call`, matching `stop_program` and the invariant that a parked program is stopped on every machine.
- In `await_program_end`, clear `on_call.process` when it points to the finished `ProgramProcess`, so an outpost process that exits or loses its bridge releases its `ProgramProcess`, `programOnOutpost` writer task, `BulkStream`, and stderr log handle immediately rather than waiting for the next call.

## Verification

- `./scripts/test-go.sh --packages -v -race -count=1 -run '^(TestACrashedProgramAtTheHomeStopsItsProcessOnAnOutpost|TestALostLinkEndsAProgramOnAnOutpostAndItsRunsAndTheNextRunStartsItAgain|TestAStopEndsTheRunsOfAnOutpostThatIsSilentAtOnceAndItsProgramWhenItIsBack)$' ./internal/daemon`: all 3 passed (`6.23s`, `9.47s`, `6.11s`).
- `./scripts/test-go.sh --packages -v -race -count=5 -run '^TestACrashedProgramAtTheHomeStopsItsProcessOnAnOutpost$' ./internal/daemon`: 5/5 passed (`5.52s`–`5.89s` each).
- `cd rust && cargo clippy --locked -p attnd-modules -- -D warnings`: passed.
- `./scripts/check-no-new-go origin/main`: passed (`Go-Test-Added: rust/attn-testworld has no outpost pair harness yet`).

## Review

- `verify-tests` reader (`9518c544-4746-41a6-85c3-128c54cac1ef`): no findings.
- Adversarial reader (`f3434b4c-fe6c-4ecc-835c-1a6c9445b08a`): no findings.
