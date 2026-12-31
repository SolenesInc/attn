# Resolve `session list --profile <name|id>` across all ledger paths (Fault 9)

Fixes Fault 9 (seed `s-7ca14k`, Unit 1 of plot `s-4jtjj9`, D4 Option A / F4).

## What changed

- Added one shared daemon-boundary resolver (`Daemon::resolve_ledger_profile` and `LedgerProfile`) in `rust/attnd/conversations/src/session_ledger.rs` used by all four session ledger paths:
  - `resolve_ledger_profile` / `session_ledger_page`
  - `run_session_list` (`rust/attnd/conversations/src/commands_session.rs`)
  - `session_tree` (`rust/attnd/conversations/src/commands_session_tree.rs`)
  - `serve_session_list` and `answer_session_list` (`rust/attnd/conversations/src/session_ledger.rs`)
- Resolution rule: exact profile ID match across live and deleted profiles, else case-insensitive (`equal_fold`) live profile name match, else refuse unbound callers with `invalid_input` (`REFUSAL_INVALID_INPUT`). Bound callers asking for a foreign or nonexistent profile receive the same empty list/tree without leaking existence.
- Documented `--profile <name|id>` in `internal/catalog/content/session.yaml`, updated `internal/prompts/content/agents/references/converse-and-observe.md`, and regenerated derived CLI help and tool schema files.
- Added wire test `session_ledger_profile::session_ledger_resolves_profile_by_name_or_id_across_all_paths` in `rust/attn-testworld/tests/wire/session_ledger_profile.rs` (with `Client::session_list` / `try_session_list` helpers in `rust/attn-testworld/src/client.rs`).

## Verification

- Confirmed on `origin/main` that the new assertions fail across all broken paths (15 failures across unbound `--profile Work`/`work`, unknown refusal, `--tree --profile Work`, deleted profile name refusal, bound own-name, and WebSocket own-name).
- Passing on this commit:
  - `scripts/testworld.sh session_ledger_profile::session_ledger_resolves_profile_by_name_or_id_across_all_paths` (`1.36s`)
  - Existing Go wire tests (`TestOmittingTheProfileNeverListsAnotherProfilesSessions`, `TestTheAppReadsTheLedgerOverTheWebSocket`, `TestTheLedgerFiltersByWorkspaceAndRepositoryAndCountsEveryChoice`, `TestAFramedSessionIsAKnownSessionOfTheAskingProfile`) with `-race`
  - `make check-rust`, `make check-cli`, `make check-types`, `make check-prompts`, `scripts/check-no-new-go origin/main`
  - Live non-production `drive-attn` CLI check (`attn session list --help`, `--profile Work`, `--profile work`, `--tree --profile Work`, `--profile NoSuchProfile` refusal)

## Pre-landing review

- `verify-prompts`: fixed `--profile <id>` → `--profile <name|id>` in `internal/prompts/content/agents/references/converse-and-observe.md`.
- `verify-tests`: moved the new daemon wire test from `internal/daemon` to `rust/attn-testworld/tests/wire/session_ledger_profile.rs` per `docs/internal/testing.md` and `scripts/check-no-new-go`.
- Adversarial code reviewer: no findings.
