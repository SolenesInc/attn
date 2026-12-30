# Store and settle cross-harness switch and go_back chat requests

Seed: `s-p9kpwx` (plot `s-2rgk7z`: Durable chat: chat tasks, one failure record, stored requests).

## What changed
- Admit cross-harness `chat_model` switches (`RequestCommand::Model`) and `chat_send` go-back commands (`RequestCommand::Send`) as `Pending` in the same chatlog commit that records `leaving_for` or takes the go-back input.
- Store `Refused` atomically on invalid/busy/recovery switches and go-back refusals, and deduplicate by `request_id` before locking (`change_chat_model`) or placing on the monitor lane (`place_session_input` for both home and outpost chats).
- Settle pending switches and go-backs atomically in the task's final commit via `Kept::settle_pending` and `Kept::settle_request_id`:
  - Switch settles `Done` on handoff (`Kept::hold`), cancel-to-old-model (`batch.stays` without `End` failure), or superseding `leaving_for`; and `Failed(end.failure)` when `unswitched` commits (`step_switch`, `Kept::give_up_switch`, or `Harness::leave` after a non-storage, non-closing, agentless `start_batch` error, restoring `head.desired` from `picked_before`).
  - Go-back settles `Done` in `Kept::turn` (clearing `head.waits_after_failure` in `Kept::open` so waiting go-back words are not stranded by an abandoned branch's failure) and `Failed(AttnFailed)` when `stays` commits.
  - `start_batch` checks `leaves_for(&head)` before returning early after a failed go-back so a queued cross-harness switch is never stranded.

## Verification
- `./scripts/check-no-new-go origin/main`, `make check-types`, `make lint-harness`, `make lint-go`, `cargo clippy --locked --tests ... -- -D warnings`: all pass.
- `attn-harness --test chatlog` (3 named tests): 3/3 pass.
- `attn-chats --test plays` (28 named tests: `switch::`, `branch::`, `branch_`, `whose_callers_leave::`, `stopping_state_`): 28/28 pass.
- `attn-testworld --test wire` (77 named tests: `chat_requests::` 25/25, `switch::` 10/10, `go_back::` 4/4, `pi_go_back::` 1/1, `silent_agent::` 12/12, `bot_branches::` 1/1, `failed_and_stopped_words::` + `returned_words::` 24/24): 77/77 pass.
- Named Go tests on 4 cores (`s-c3h8en/go-tests-by-name.txt` 245/245 remaining + `s-p26eve/go-tests-chat-missing.txt` 152/152 runnable): 397/397 pass, 0 failures, 0 retries.

## Review
- Reviewed by Reviewer delegate (`1036dfe9`, `s-ff5hk8`: `review-f40e774195.md`, `review-e1a42b2d42.md`, `review-569c00917c.md`, `review-2c401b051a.md`). Every P0/P1 fixed and verified; final verdict: May land (0 P0, 0 P1).
- `verify-harness` (`make lint-harness` 0 violations), `verify-tests`, and `verify-perf` satisfied.
