# Re-land Unit 4 (`Host::commit_runtime` + atomic PR upserts) with `/resume` hang fix

Re-lands Unit 4 (`s-m7byjw`, originally `cd52501185`, reverted as `549936467c` in `s-agfhar`) on top of `549936467c` with the Codex `/resume` hang fixed (`s-0x1f8p`).

## What changed
- Unifies `Host::commit_runtime(monitor, view, cost) -> Result<After, Error>` and removes the `Saver` / `Home` split, `BusHold` deferral map, and `catch_up` machinery.
- Folds PR link upserts atomically into `Store::save_session_runtime_bundle`.
- Fixes `Monitor::apply_conversation` (`rust/attn-session-monitor/src/saver.rs`): captures the pending head's `Option<Arc<ConversationReceipt>>` under the same lock that sets `conversation_applying = true`, and compares the head entry by receipt identity (`Arc::ptr_eq`) rather than comparing `Conversation` by value or relying on revision movement. When a second identical conversation proposal (e.g. `SessionStart` hook arriving before `hand_over` on an in-place `/resume` into a closed session) sits at head after the first settles, `apply_conversation` now refreshes and settles it instead of stranding its receipt.
- Adds deterministic pausepoint regression test `unapplied_verdicts::a_codex_resume_into_a_closed_session_settles_session_start_arriving_before_bind` (`conversation-move-saved` + `conversation-receipt-awaited`).

## Verification
- New pausepoint test: FAILED on `cd52501185` (60s hang on `prompted`), PASSED on `bc8524d54e` (10.82s).
- `TestCodexResumeFromATerminalWithNoConversationYetReopensTheClosedSession`: 20/20 PASS on `bc8524d54e` (and 20/20 on `298b36f638`).
- `TestAConversationResumedInAnotherProfileIsThatProfilesOwnSharedCodexSession/renames_again_after_other_profile//resume`: 20/20 PASS on `bc8524d54e` (and 20/20 on `298b36f638`).
- `TestASetupRefusesASecondAgentWhileItLaunchesKeepsItsAgentWhenTheAppThatAskedDropsAndStartsAnotherOnceItIsIdle`: paired 20/20 PASS on `bc8524d54e` and 20/20 PASS on `549936467c`.
- All named tests across `codex_hidden_wire_test.go`, `codex_shared_wire_test.go`, `codex_restart_wire_test.go` (47/47), `conversation_wire_test.go`, `shared_conversation_wire_test.go`, `monitor_conversation_stack_test.go` (31/31), remaining Unit 4 `internal/daemon` (41/41), Unit 4 `cmd/attnd` (27/27), Rust named tests (32/32), `cargo fmt`, `cargo clippy`, and `make lint-go` passed.
