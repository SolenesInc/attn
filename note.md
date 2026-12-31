# Wait for open journal close and agent_ended in `Stage::rests`

Fixes CI run `52903234174` (`late_press_claude_two_step_restore_first_step_refusal_stops_retrying` panicking at `given_up.rs:236` with `claude never restarted: []`).

## Cause

When a play exits a fake agent directly (`{"exit":0}`) and loops `while stage.running().is_some()`, `Event::ProgramGone` clears `stage.has_agent()` before `attn-pty-host` writes the `x 0` exit line to the journal and before the daemon closes the open journal and finishes `Chat::agent_ended`.

`Stage::rests` previously checked only `self.is_passing || self.has_agent() && self.passed_at < position`, so it returned `true` immediately while `journal_host != journal_ended` and `state.follows` still pointed at the exited agent. Under CPU contention, the subsequent `mode` pick and `deliver` committed before `x 0` reached the journal, causing the daemon's watch loop to pump the message into the dead agent's outbox and then legitimately fail it with `FailureKind::AgentExited` (`stop_reason = "unsent"`, `"Claude Code ended before it read these words"`) and return the words via `unread`.

## Fix

In `rust/attn-chats/tests/play/mod.rs`, `Stage::rests` now returns `false` immediately if `self.gone` and waits while:

```rust
self.is_passing
    || self.ends > 0
    || (!self.has_agent() && self.has_open_journal())
    || (self.has_agent() && self.passed_at < position)
```

No sleeps, retries, wider assertions, or longer guards.

## Verification

Paired 4-core load counts (`taskset -c 0-3`, 16 concurrent workers):

| Play | `c0192ad578` | `2c2fedacfb` | `bbb66073ac` | `3a9ac1c0f2` (Reviewer) | `0b1b437296` (Builder / Reviewer) |
| --- | --- | --- | --- | --- | --- |
| `late_press_claude_two_step_restore_first_step_refusal_stops_retrying` | 3/40 | 2/40 | 2/40 | 2/50 | 0/60 · 0/50 |
| `late_press_claude_closed_pick_restore_step1_confirm_races_new_pick` | 0/40 | 1/40 | 0/40 | 0/50 | 0/60 · 0/50 |
| `late_press_claude_closed_pick_wider_refusal_keeps_open_turn_and_steer` | N/A | 2/40 | 4/40 | 3/50 | 0/60 · 0/50 |

- 12 targeted plays (Builder) + 21 targeted edge-case plays (Reviewer) covering `in_doubt_steers`, `late_press` ACP, `given_up`, `dies_when_the_program_ended`, `dies_when_the_end_of_the_program_was_handled`, `stops_before_a_batch_of_claude_is_kept`, and `text::with_a_new_daemon_after_each_step`: all pass.
- `rustfmt --edition 2024 --check`, `make lint-harness`, `cargo clippy --locked -p attn-chats --tests -- -D warnings`: all pass.
- `verify-harness` and `verify-tests`: 0 findings.
- Reviewer delegate (`s-epawvb`, `ag-kc25bh`): APPROVE, 0 P0/P1 findings (note: both Builder and Reviewer ran on `agy` per configured roles).
