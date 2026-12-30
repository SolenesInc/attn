Part A of L5 (seed `s-qehrgg`, plot `s-0kyshm`): linked chat family storage, `CHAT_DRIVER` MCP actor authentication, and `Close tile` / whole-family `Close session` / Ledger Resume seams.

No production code creates session links yet (Part B of `s-qehrgg` wires the protocol-2 `attnx` driver); behavior for unlinked sessions, released protocol-1 `attnx` (`CHAT` credentials), and shared-server `EachCall` callers is unchanged.

### What changed
- Added home DB migration `1798640831730517_session_links.sql` (`session_links`, `session_drivers`, unique constraints, `AFTER DELETE ON sessions` triggers), regenerated `schema.sql`/`schema.sqlite.gz`, added profile-delete and home-move classification, and implemented `rust/attn-store/src/session_links.rs` plus `SessionClose::keeps_log` (30-day retention in `spent_chat_logs` for `bot_id == ''`).
- Added `CHAT_DRIVER` (`d.<main>:<driver_file>.<sig>`) credential verification in `agent_credential.rs` and `agent_tools.rs` validating `_meta["attn/actor"]` against live driver, root, conversation, and profile while keeping legacy `CHAT` credentials and `CalledFrom::EachCall` untouched.
- Updated `runs_without_tile`, `desktops.rs`, `session_close_guard.rs`, `session_close.rs`, `agent_close.rs`, `session_reopen_resolver.rs`, and `session_reopen/runtime.rs` for `Close tile` / desktop close off-desktop preservation, whole-family `Close session` (committing `main` first, never dropping `main`'s teardown on a member close error, refusing subagent self-close and `main` closing itself via a subagent target), and whole-family Ledger Resume.

### Review & checks
- Reviewed by three independent readers (`verify-harness`, `verify-tests`, adversarial code reviewer) and the Orchestrator (`n-f66h0t`, `n-cyf0qh`); all confirmed findings addressed.
- Verified with `make check-migrations`, `make check-schema`, `make lint-harness`, `make check-rust`, `make check-workspace-lints`, new schema/store/wire tests, and existing close/reopen/profile-delete/agent-tools regression tests.
