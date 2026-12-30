# Retry chat storage before stored-request lookups

Seed: `s-p9kpwx` (follow-up fix for `9245484e62` after main CI run `52763282404` caught `paused_chat::a_chat_whose_log_cannot_be_written_shows_its_run_as_failed_until_it_works_again`).

## What changed
- Call `log.asked(&session)` before `log.chat(&session).request(...)` in `attnd/monitor/src/leaves.rs::place_session_input` and `attnd/agents/src/chat_talk.rs::stored_chat_request` so chats recovering from `StorageFailed` clear their cached failure before the pre-check read.
- Fall through to `monitor.place` if the pre-check read fails in `place_session_input` so storage errors retain their normal handling.
- Added `paused_chat::picking_a_model_of_a_chat_that_can_be_written_again_succeeds` in `rust/attn-testworld/tests/wire/paused_chat.rs`.

## Verification
- `cargo clippy --locked --tests -p attnd-monitor -p attnd-agents -p attnd -p attn-testworld -- -D warnings`: pass.
- `attn-testworld --test wire` (`paused_chat::` 8/8, `chat_requests::` 25/25, `switch::` 10/10, `go_back::` 4/4, `pi_go_back::` 1/1): 48/48 pass in 8.20s.

## Review
- Reviewed and approved by Orchestrator (`Chat error handling`, `9849c31a-2158-4732-83f2-3256eca013fe`) directly as a net -4 line fix to restore red `main`.
