# Declare/map 12 refusal codes and generate closed RefusalCode enum

Wave 4 Unit 2 (`s-rkx896`, part of `s-5j3rvh`).

## Summary

- Declared 8 refusal codes in `internal/catalog/content/*.yaml` (`cross_profile`, `seed_not_found`, `no_message`, `not_chief`, `the_user_wrote`, `not_attns_turn`, `not_in_a_run` on their commands, and `home_unreachable` under `server.errors` in `server.yaml`).
- Mapped 4 undeclared codes to existing declared equivalents (`sender_session_not_found` and `caller_session_not_found` -> `session_not_found`, `skill_not_found` -> `not_found`, `skill_incomplete` -> `invalid_input`), after verifying zero callers or tests match the removed strings.
- Updated `cmd/cligen` to generate closed `pub enum RefusalCode` from catalog `errors:` (server + commands), protocol `enum Refusal`, and `usage`, plus `SERVER_FIXES` fallback in `Layer::run` (serving `CommandError::Retryable`, which carries no `fix` field).
- Required `RefusalCode` in `CommandError::refuse`, `CommandError::retryable`, and `CommandError::Retryable.code`, while keeping `Refusal.code` as `String` so legacy handlers and forwarded remote refusals stay intact.
- Added `Server.errors` parsing and validation parity in both `internal/catalog` and `rust/attn-modules/src/catalog.rs`.

## Verification

- `make check-types`, `make lint-go`
- `cargo test --locked -p attn-foundation --test command_error --test values`, `--doc command::CommandError`, `clippy`
- `cargo test --locked -p attn-modules --test catalog a_catalog_is_read_and_refused_as_in_go`, `cargo test --locked -p attnd --test features`
- Targeted Go tests in `internal/catalog`, `cmd/cligen`, and 7 wire tests in `internal/daemon`; `scripts/testworld.sh the_page_makes_a_skill_changes_it_with_its_files_and_removes_it`
- Verified live refusals with `Fix:` hints on isolated non-production instance `refusal-c4` for `not_attns_turn`, `not_in_a_run`, `cross_profile`, and `not_chief`:

```text
not_attns_turn: {attn turn hide} works only in a bot chat, in a turn that a note from attn started. A routine's run stays silent by ending without {attn routine report}.
Fix: In a routine's run, finish without calling {attn routine report} to stay silent; elsewhere, do not call {attn turn hide}.

not_in_a_run: {attn routine report} works only in a routine's run.
Fix: Call {attn routine report} only during a routine's run; outside one, answer in the chat instead.
```

## Review

Reviewed by the Wave 4 Orchestrator (`fd2bf575-82f0-4215-b16f-adb2150bc6dc`) along with `verify-prompts` and `verify-tests`: removed redundant `as_str()` assertions in `command_error.rs`, ran `attn-foundation --test values`, documented `SERVER_FIXES` for `CommandError::Retryable` in the commit message, and attached the full verification log to `s-rkx896`.
