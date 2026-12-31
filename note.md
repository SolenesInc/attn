# Read `carried_core` in analytics mirror and home move wrap-up

Fixes bugs `8d12861` and `dde06e1` left over from Unit 1 (`c394f990c4`), where session runtime fact payloads moved from `snapshot` to `core` (`RuntimeFactPayload`), leaving two readers in `attnd-home` with private `snapshot` decoders that always returned `None` and fell back to live state.

## What changed

- `rust/attnd/home/src/analytics_mirror.rs` (`state_at_event`): deleted private `Carried`/`Snapshot` decoder and switched to `self.carried_core(event)`, keeping the live-state fallback via `session_runtime_view(session)`.
- `rust/attnd/home/src/home_move_wrap_up.rs` (`wrap_up_for_move`): deleted private `StateChanged`/`ChangedTo` structs and switched the `SESSION_STATE_CHANGED` subscriber to `d.carried_core(&event)`, keeping the live-state fallback via `d.session_automation_works(&session)`.
- `rust/attn-testworld/tests/wire/analytics_mirror.rs`: regression test `a_delayed_analytics_record_keeps_the_state_at_its_event` proving a delayed analytics mirror preserves `waiting_input` from the event's `carried_core` after the session has already moved back to `working`.
- `rust/attn-testworld/tests/wire/home_move_wrap_up.rs`: regression test `a_move_wrap_up_sees_a_finish_even_when_the_session_works_again` proving `wrap_up_for_move` records an automation session's finish from the event's `carried_core` even when a second turn is already `working` by the time the subscriber runs.

## Verification

- Unfixed reproductions:
  - `./scripts/testworld.sh a_delayed_analytics_record_keeps_the_state_at_its_event` — FAILED (0.53s): all 4 replayed `session.state.changed` records stamped `"working"`.
  - `./scripts/testworld.sh a_move_wrap_up_sees_a_finish_even_when_the_session_works_again` — FAILED (61.03s): stalled awaiting `home_move_result`.
- Fixed passing runs:
  - `./scripts/testworld.sh a_delayed_analytics_record_keeps_the_state_at_its_event` — ok (0.48s)
  - `./scripts/testworld.sh a_move_wrap_up_sees_a_finish_even_when_the_session_works_again` — ok (1.05s)
  - `./scripts/test-go.sh --packages -v -count=1 -run '^TestTheMirrorLeavesSessionCostFactsOutOfTheOutbox$' ./internal/daemon` — PASS (0.42s)
  - `cd rust && cargo fmt --check && cargo clippy --locked -p attnd-home -p attn-testworld --tests -- -D warnings && cargo test --locked -p attn-harness runtime_fact_payload_keeps_settled_by_and_falls_back_on_pre_upgrade_snapshot` — ok (0.00s)

## Review

- Reviewed by the plot's Orchestrator (`Waiting simplification · Orchestrator`, `s-3ch7s9`) at `e42d2af0df`: approved, no findings.
- `verify-tests` check: no findings.
- Audited `rust/`, `native/`, and `internal/` for any remaining readers of the old `snapshot` payload field on session runtime facts; none found.
