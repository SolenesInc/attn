## Why

`TestAReloadedShellIsShownWithoutTheExitOfItsLastRun` failed deterministically on Linux after `4d6c9f367e` (land bug `af8fbb0`, seed `s-rf2fe5`): reloading an exited shell emitted a `session_state_changed` frame carrying `state_reason: "process_exited"` and the previous run's `terminal_exit` (code 42).

`Monitor::restart` was split into `self.begin(launch).await` followed by `self.update_evidence(...)`. When `4d6c9f367e` added `locked.resolve_soon()` inside `begin()`, the resolver woke while `begin()` was awaiting `publish()` with `locked.reason` cleared and `watch.terminal.process` still set to `Claim::Exited` from the prior run. That resolved `idle`/`process_exited` on the new view and projected `session_state_changed` with the old `terminal_exit` before `clear_exit_screen_before` ran.

## What changed

- `rust/attn-session-monitor/src/evidence.rs`: unified `Monitor::begin` and `Monitor::restart` into `begin_with(launch, Option<Evidence>)` so `restart` replaces launch state, `watch.terminal`, and `locked.evidence` under one lock before calling `resolve_soon()` and `publish()`.
- `rust/attn-session-monitor/tests/restarting.rs` + `tests/support/world.rs`: added a deterministic regression test (`restarting_an_exited_monitor_never_resolves_the_previous_runs_exit`) that runs `resolve_due` while `restart` is paused after `commit_gate` drops.
- `rust/attn-session-monitor/testdata/replayed.json`: updated the 10 `Restart` replay entries where `InitialPromptOwed: true` now appears on the `Restart` view itself instead of waiting for the subsequent `HarnessStarting` view.

## Verification

- Before fix (`d75d3ad1a9`): `TestAReloadedShellIsShownWithoutTheExitOfItsLastRun` failed **5/5** on Linux (`./scripts/test-go.sh --packages -v -count=5 ... ./internal/daemon`); `restarting_an_exited_monitor_never_resolves_the_previous_runs_exit` failed **1/1** (0.00s).
- After fix (`659f5b044b`):
  - `restarting_an_exited_monitor_never_resolves_the_previous_runs_exit`: **1/1 pass** (0.00s)
  - `the_monitor_answers_its_recorded_evidence_as_gos`: **1/1 pass** (0.50s)
  - `TestAReloadedShellIsShownWithoutTheExitOfItsLastRun` (`-race -count=10`): **10/10 pass** (5.555s)
  - `TestAReloadedShellIsShownWithoutTheExitOfItsLastRun`, `TestAShellReloadedWhileItsLastRunIsStillEndingIsShownWithoutThatExit`, `TestAReloadedPluginSessionCarriesItsOpeningPromptUntilItStartsWorking` (`-race -count=5`): **15/15 pass** (13.833s)
  - `scripts/testworld.sh an_outpost_agent_keeps_waiting_input_and_turn_dismissal_after_outpost_reboot a_background_approval_after_a_verdict_settles_with_a_new_turn_and_timestamp`: **2/2 pass** (3.28s)
  - `cargo fmt --check` and `cargo clippy --locked -p attn-session-monitor --all-targets -- -D warnings`: clean.
- Pre-landing review: `verify-tests` and adversarial reader both reported no findings.
