## Summary

Add `recovering_a_chat_waits_for_another_that_has_its_file_locked_for_a_moment` in `rust/attn-harness/tests/chat_sessions.rs` (seed `s-91vn09`, plot `s-2rgk7z`).

Every production path to create, open, upgrade, recover, convert, checkpoint, and back up a chat session file already uses `open_file` (`BUSY_TIMEOUT = 5 s`, `PRAGMA journal_mode = WAL`) and `TransactionBehavior::Immediate` (from `9c411f27e2` and `5cd0884a8a`), so no production change is needed. Creation and steady-state commits share `File::transaction`'s `Immediate` begin (already exercised by `a_commit_waits_for_another_that_has_the_session_locked_for_a_moment`); this test covers recovering a killed daemon's chat with a running task (`Chat::finish` -> `Runner::drive()` task takeover commit) while a second SQLite connection contends with `BEGIN IMMEDIATE; COMMIT`.

## Verification

- `recovering_a_chat_waits_for_another_that_has_its_file_locked_for_a_moment` on `427d846e82` (`Immediate`): 20/20 passed on all cores, 20/20 passed on 4 cores (`taskset -c 0-3`), and 20/20 passed side by side with `a_commit_waits_for_another_that_has_the_session_locked_for_a_moment` on 4 cores (0.27–1.02 s).
- With `File::transaction` reverted to `TransactionBehavior::Deferred` in a detached throwaway worktree: 10/10 failed on all cores and 10/10 failed on 4 cores (and 20/20 failed on `[6, "task"]` in the Reviewer's trace) with `Failed("database is locked")`.
- `rustfmt --edition 2024 --check rust/attn-harness/tests/chat_sessions.rs`: clean.
- `cargo clippy --locked -p attn-harness --tests -- -D warnings`: clean.
- `make lint-harness`: `harnesslint ok · 3s`.

## Review

- Reviewer delegate (`s-zbs9pp`, Gemini 4 Neon / `agy`, same model as Builder): requested removing the duplicate creation/upgrade test on `dcc2c103b9` (16/17 of its `Deferred` failures duplicated `a_commit_waits_for_another_that_has_the_session_locked_for_a_moment`, and v0.20.0 upgrade cannot fail under `Deferred` on `attnx-kernel 57fb364`); fixed in `427d846e82` and approved (`APPROVE`).
- Pre-landing fresh readers: `verify-tests` + `verify-harness` reader and adversarial reader (`finding.md`) both reported no P0/P1 findings.
- `verify-perf`: not applicable (test-only change).
