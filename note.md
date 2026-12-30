# Fix bot routines failing after moving to a harness without efforts

## Cause

Real OpenCode 2.6.7 returns a `thought_level` config option (`currentValue: "default"`) in ACP `configOptions` for models such as `opencode-go/deepseek-v4.1-flash` and `opencode/deepseek-v4.1-flash-free`, even though OpenCode's chat definition declares `EffortSource::None` (`facts.options.effort_pin == false`).

The harness switch (`chat_model`) already cleared `desired.effort` to `""`. When the bot's chat subsequently ran on OpenCode, `rust/attn-chats/src/acp/handler.rs` read `CATEGORY_THOUGHT_LEVEL` into `applied.effort` and settled `desired.effort = "default"` into the chat log. Starting a routine (`start_routine_chat`) then copied `desired.effort` into `SpawnSessionMessage.effort`, which `spawn_pipeline` refused with `agent "opencode" does not support effort pins`.

## Changes

- `rust/attn-chats/src/acp/handler.rs`: ignore ACP `thought_level` options in `model()`, `started()`, and `reconcile_model()` when `!facts.options.effort_pin`, and silently clear any already-persisted `desired.effort` on such harnesses instead of sending `set_config_option` or emitting a refusal notice.
- `rust/attn-chats/src/acp/model.rs`: omit `default_effort` from the model catalog when `def.efforts == EffortSource::None`.
- `rust/attnd/crew/src/routine_runs.rs`: in `start_routine_chat` and `match_bot_chat`, omit/clear `effort` when `!facts.options.effort_pin` so routines also recover for pre-existing bot chats persisted before this fix, while keeping picked efforts on harnesses that support them.
- `internal/fakeagent/acp_recorded.go` & `internal/fakeagent/journals/opencode.efforts.json`: add OpenCode 2.6.7's measured `thought_level` config options for `opencode.journal` models.
- `rust/attn-testworld/tests/wire/session_models.rs`: add regression test `a_bots_routines_start_after_its_chat_moves_to_a_harness_without_efforts` (failed pre-fix with `Some("default")`, passes post-fix in 2.51s).
- `rust/attn-chats/testdata/plays/`: re-record the 8 OpenCode plays whose synthetic ACP recordings report `thought_level`.

## Verification

- Wire regression test: `scripts/testworld.sh a_bots_routines_start_after_its_chat_moves_to_a_harness_without_efforts` (pass, 2.51s; failed before fix).
- Adjacent wire tests: `a_routine_runs_on_the_model_of_its_bot_after_the_harness_stops_listing_it` (0.70s), `chat_state_commands_reflect_harness_capabilities_and_deduplicate_builtins` (0.99s).
- ACP plays: 13/13 named OpenCode/Codex/switch play tests in `attn-chats` (8.49s).
- Go fakeagent/ACP wire tests: `TestAnOpenCodeChatGetsAttnsToolsOverHTTPAndAttnsInstructionsInFrontOfItsFirstPromptOnly` and `TestEachChatModelOffersTheEffortsItsAgentOffersOnIt` (0.676s).
- Lints: `make lint-harness` (0 violations), `make lint-go` (pass).
- Live non-production instance (`rtneffort` via `drive-attn`): created bot `Dag`, switched to `opencode` / `opencode-go/deepseek-v4.1-flash` against an ACP stub returning `thought_level: "default"`, ran a chat turn, then ran `attn routine run --bot Dag "Weekly look"` — routine started and finished (`delivered`, `Checked.`), instance cleaned.
- Reviews: `verify-harness` (no findings), adversarial reader (no findings), `verify-tests` (1 confirmed finding: replaced `await_session(..., STATE_IDLE)` waits in the new test with turn-unique `watch_chat` assistant-row + idle waits).
