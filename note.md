# Disarm `module-program-ended` pause point before restarting in `module_programs` test

Seed: `s-kr87cw` (follow-up fix for CI run `52673026647` on `74fba99a0f`).

## Root cause

In `module_programs::a_started_program_runs_the_new_files_after_a_push_and_an_undo`, `w.pause_at("module-program-ended")` remained in `World.pauses` across `w.restart()`, where `begin_run()` resets `reached_in_this_run = false`. When `stop_req` stopped the restarted `adapter`, `await_program_end` froze at `pausepoint::at("module-program-ended")` before `p.exited.cancel()`. Whenever `start_req` arrived before `state.processes.remove` (~2–3% under concurrent load), `sync_once_ended` waited forever on `p.exited`, causing the 60s hang on `module_data_changed`.

## Fix

- Added `Pause::disarm(self)` in `rust/attn-testworld/src/pauses.rs` (asserts the point was reached, removes it from `state.points`, and releases any queued arrivals).
- Called `ended.disarm()` after `held.release()` in both tests in `rust/attn-testworld/tests/wire/module_programs.rs`.

## Verification

- `cargo fmt --all --check` and `cargo clippy --locked -p attn-testworld --all-targets -- -D warnings`: exit `0`
- `./scripts/testworld.sh module_programs`: 2/2 passed (0.30s)
- 240 concurrent stress runs (15 rounds × 16 concurrent) of `module_programs::a_started_program_runs_the_new_files_after_a_push_and_an_undo`: 240/240 passed (vs reproducible failure in rounds 1, 3, and 9 before the fix)
