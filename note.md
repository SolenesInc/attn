Fixes two slow-runner timeout mechanisms from sheriff investigation `s-701g3d` (repair seed `s-6wdyat`):

1. **Outpost removal (`outpostssh::Client::remove`, `ws_outposts::stop_removed_outpost`):**
   - Previously wrapped all four sequential SSH commands (`-O check`, `enrollment status`, `enrollment leave`, `daemon stop`) in one 10 s wall-clock `ANSWER_WITHIN` timeout, even though `daemon stop` alone waits up to 7 s (`5 s SIGTERM + 2 s SIGKILL`).
   - Now gives each step its own 15 s `REMOVE_STEP_TIMEOUT` on the daemon's `Clock` (`REMOVE_STEP_TIMER = "outpost-remove-step"`), matching SSH's 15 s `ConnectTimeout`/`ServerAliveInterval` and honoring the stepped clock in tests.
   - Added deterministic stepped-clock integration test `rust/attn-links/tests/remove_timeout.rs` (0.01 s).

2. **Home update staging (`StagingHome`, `HomeStagingGuard`, `run_home_dial`, `app_machine_staged_stack_test.go`):**
   - `run_home_dial` previously kept arming `bridge-retry` while `updateHome` was staging a build for the home (which stays on the old build until `switch_home_binaries` runs), causing 32 refused reverse-bridge SSH dials/second when tests fired `bridge.RetryTimer`.
   - `run_home_dial` now waits while `StagingHome` is active and wakes when staging ends or `redial_home()` fires after `switch_home_binaries`.
   - `TestAnAppMachineThatInstalledWithItsHomeAwayStagesTheHomesOutpostBeforeTheHomeSwitches` also awaits the home's `"fleet"` run entering `staging`/`applying` before `homeStaged.Take()`, giving each machine's staging its own hang guard.

### Verification

- Delayed reproductions (before -> after, `scripts/test-go.sh --packages` on Linux):
  - `TestOutpostsPairRestartRefuseSecondHomeAndRelease` (+11 s on `enrollment leave`): failed at `outposts_stack_test.go:131` (71.43 s) -> **PASS** (25.21 s).
  - `TestAnAppMachineThatInstalledWithItsHomeAwayStagesTheHomesOutpostBeforeTheHomeSwitches` (+35 s on `_outpost-install`): failed at `app_machine_staged_stack_test.go:252` (63.75 s) -> **PASS** (77.00 s).
- 1-CPU benchmark (`taskset -c 0`, 3 runs, no delay): `11.33s / 11.40s / 11.58s` (median 11.40 s) -> `8.37s / 8.53s / 8.37s` (median 8.37 s, -26.6%).
- Targeted checks on clean tree: `remove_timeout` (0.01 s, `--nocapture`), `attn-links` `every_step_leaves_what_gos_leaves` (9.76 s), 4 named `cmd/attnd` tests (13.59 s) + `-race` on `TestAnAppMachineThatInstalledWithItsHomeAwayStagesTheHomesOutpostBeforeTheHomeSwitches` (41.61 s), `cargo clippy --all-targets -- -D warnings`, `make lint-go`.
- Pre-landing review: `verify-tests` (1 confirmed finding: leak `StepHub` in `remove_timeout.rs` to avoid `stepclock` thread panic on teardown — fixed) and adversarial code reviewer (no findings).
