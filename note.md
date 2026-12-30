## Summary

Fixes the red Linux CI failure in `TestAnACPChatAndAChatSwitchedFromClaudeToACPStayUncompacted` (seed `s-kc0jkd`) and the two product defects it uncovered during a failed post-save cross-harness switch takeover:

1. **Stale session monitor & split-brain chat log after post-save takeover failure (`rust/attnd/agents/src/chat_switch.rs`, `rust/attnd/monitor/src/leaves.rs`, `rust/attn-chats/src/chat/switch.rs`)**:
   - `save_session_agent` announced `SESSION_REREGISTERED` before updating the session monitor, so a switch cancelled/timed out before `relearn_monitor_adapter` left `monitor.agent` on the old harness while `sessions.agent` held the new harness. Subsequent `chat_send` deliveries routed back to the old harness, which could steal the unheld chat log via `Chat::hold`.
   - Fixed by syncing the monitor before announcing local saves, syncing the monitor (serialized under `chats.switching` on mismatch) before `monitor.place`, and rejecting `Chat::hold` when another harness owns the session in the store.
2. **Stranded waiting messages when takeover fails past `set_session_agent` (`rust/attn-chats/src/chat/switch.rs`, `rust/attn-harness/src/harness/{chat,events}.rs`, `rust/attnd/agents/src/chat_switch.rs`)**:
   - `switch_soon` previously ran `goes_on_with` only on the old harness, which saw `stays == false` when `sessions.agent` already moved to the new harness, leaving waiting inputs in `chat.log.due()` stranded.
   - Fixed by handing post-save failed switch recovery to the owning harness via `Events::switch_failed` -> `Daemon::chat_switch_failed` -> `ChatPart::goes_on_with`, which syncs the monitor, holds the chat, and serves waiting messages.
3. **Test switch completion wait & regression (`internal/daemon/chat_compaction_wire_test.go`, `rust/attn-testworld/tests/wire/switch.rs`)**:
   - `TestAnACPChatAndAChatSwitchedFromClaudeToACPStayUncompacted` now awaits `pausepoint.ChatSwitchDone` before advancing the fake clock 6m past the 2m `SWITCH_TRIPWIRE`.
   - Added `switch::waiting_words_and_later_words_go_to_the_new_harness_after_takeover_fails_past_save` in `rust/attn-testworld`.

## Verification

- Before fix (`1ae70d3744`, Linux `ai-sandbox`): `12 × 3` parallel runs of `TestAnACPChatAndAChatSwitchedFromClaudeToACPStayUncompacted` failed `5/12` processes with the exact CI error (`Codex has this chat now, but could not take it over: context deadline exceeded` -> `fakeagent: the daemon ran a headless claude task the test never answered: "first on codex"`).
- After fix: `12/12` parallel processes (`36/36` runs) passed; targeted Go `-race` switch tests passed; Rust testworld switch tests (`waiting_words_and_later_words_go_to_the_new_harness_after_takeover_fails_past_save`, `a_chat_shows_the_harness_that_it_has_after_two_switches_that_failed`, `waiting_words_are_answered_on_old_harness_after_switch_timeout_and_give_up`, `a_switch_whose_new_harness_takes_too_long_ends_as_failed_and_the_chat_goes_on_where_it_was`) passed; `make lint-harness` and `make lint-go` passed.
