## Summary

Extracted `attnx`'s per-conversation stream state and reduction out of `Mapper` into `rust/attn-chats/src/attnx/stream.rs` (`Stream`, `StreamStep`, `StreamContext`) and flattened `StreamState` / `StreamConfig` structs in `rust/attn-chats/src/attnx/state.rs`, routing only the main stream through `Stream` in this landing (L1 of `s-0kyshm`, seed `s-6w1trm`). Isolated chat handle lookup (`open_chat_handle`, `lookup_launch_chat`) from process launch (`launch_chat_process`) in `rust/attn-chats/src/chat/harness.rs` without changing the 1:1 session-to-chat mapping, and left `chat/conn.rs` untouched for clean rebases with `s-c3h8en` and `s-jk9gth`.

Added a plays harness regression test (`attnx_notices_a_command_that_ends_after_input_is_sent_before_attnx_starts_its_run`) covering a background command completing after attn sends input and before attnx starts its run.

## Verification

- **Before/after C3 fixture diff:** Replayed 7 focused scenarios (`approval_surviving_reconnect`, `duplicate_item`, `background_during_after_and_before_start`, `reconnect_after_partial_answer`, `branch_navigation`, `crash_with_background`, `skills_empty_and_reconnect`) on base (`53ec42878b`) and after extraction; `diff -u` produced 0 bytes across timelines, holds, outgoing stdio messages, and DB rows.
- **Persisted JSON compatibility (`#[serde(flatten)]`):** Verified in a scratch check that base `Saved` and `Config` with every field set (`balance_paid`, `said`, `steering`, `background`, `cut`, `stopOnOpen`, `conversation`, `after`, `models`, `shownProblems`) decode identically and re-encode to equal JSON values.
- **Rust tests & lints:** 32 named `attn-chats` plays (attnx sessions 1–4 plain/restarts/committing/committed/stops/lost, attnx random 301/305/319/322/336/339, accounts, stops, failed_starts, skills, balance, background, plus claude/pi/opencode plays), `attnx::items` unit tests, `scripts/testworld.sh attnx_skills_populate_update_clear_and_reset_on_harness_switch`, native wire test `wire::chat_tile::a_working_chat_folds_heading_only_thoughts_into_the_live_line_until_opened_while_prose_stays_visible`, `make lint-harness` (0 violations), `cargo fmt --all --check`, `cargo clippy --locked -p attn-chats --all-targets -- -D warnings`, and Rust check scripts.
- **Go wire tests (`internal/daemon`):** 24 named wire tests across `attnx_chat_wire_test.go`, `attnx_go_back_wire_test.go`, `chat_approval_wire_test.go`, and `chat_compaction_wire_test.go` passed via `./scripts/test-go.sh`.

## Review

- Orchestrator review (`n-7m95k6`): restored all ~25 moved doc comments (`R1`) and proved `Saved`/`Config` `#[serde(flatten)]` compatibility with a scratch check (`R2`).
- Independent pre-landing readers: `verify-harness` (no findings), `verify-tests` (no findings), Adversarial Correctness (no findings), Adversarial Every-Surface & Extra-Machinery (no findings).
