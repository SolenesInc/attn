# Add opaque DisplayReason and replace remaining 22 internal error-string matchers (`s-7k3yxm`)

Part of Wave 3 plot `s-30m0zw` (Unit 2). Adds opaque `DisplayReason` (no `Deref<Target=str>`, `AsRef<str>`, `as_str`, or string matchers) and replaces all remaining internal attn-to-attn error-string matchers (the 22 F2 sites plus `crew/src/routines.rs:139`) with typed errors, codes, and optional wire/stored fields while keeping user-facing wording and rolling-upgrade compatibility intact.

## Commits

1. `a222219947` — Add opaque `DisplayReason` (`cli/protocol/src/display_reason.rs`, re-exported with 4 compile-fail doctests in `rust/attn-foundation/src/display_reason.rs`), apply it to `TileDocument.error` (via TypeSpec `scalar DisplayReason`), `CallRejected.reason`, and `hello::Refusal.detail`; classify legacy omitted `CallErrorCode` at bridge decode before text becomes `DisplayReason`; split `bridge::Kind::{Eof, UnexpectedEof}`; carry optional `Refusal.move_id`.
2. `1e277e88a5` — Add `ERR_SHUTTING_DOWN` in `pty-host` and `attn-ptyhost`, map it (plus legacy `ERR_IO` with `"host is shutting down"`) to `ptybackend::Kind::HostRetired` in `rpc_error`, add `Kind::{WouldBlock, BrokenConnection}` and `Error::is_attach_retryable`, and delete `has_text`.
3. `260447bd51` — Replace daemon, `attn-git`, and CLI internal matchers: `LoadError::{Missing, Other}` (`doc_collab.rs`), `daemonctl::StopError::OwnProcessTree` (`instance/clean.rs`), `BadName::reason()` + `StoreError::with_detail()` (`crew/bots.rs`), `StoreError::Kind::DiskFull` + `attn_git::Cause::DiskFull` via centralized `attn_git::git::command::{git_output_indicates_disk_full, classify_git_failure}` + preserved error chains across automation delivery (`automations_deliver.rs`), `attn_git::Cause::MissingDirectory` + `Error::ended_by` (`attn-git/src/failure.rs`), `raw_params` (`plugins/driver.rs`), `ScheduleError::Invalid` (`routines.rs`), `FlagErrorKind` (`cli/attn`, `attnd/commands/src/analytics.rs`), and `SendError::{daemon_error, timed_out}` (`cli/attn`).
4. `8f91088137` — Replace chat, Brout, terminal attach, and daemon-start matchers: `AttachResultMessage.retryable` (propagated via `CallErrorCode::Transient`), `Failure.{no_model, not_sent}` / `ChatFailure.{no_model, not_sent}` with decode-time legacy `no_model` inference for stored/wire failures, `ChatNoticeRow.reason` on `compaction_failed` notices, single `EndpointState` in `attnd-state` exposed via computed setting `brout.endpoint_state`, and `attn_client::StartFailure { message, install_command }`.
5. `e42060e7de` — Document user-approved single-implementer fields `Failure.{no_model,not_sent}` (ask `a-dnef3s`) in `docs/internal/harness-contract.md`.

## Verification

- `make check-types`, `make check-cli`, `make check-rust`, `make check-native`, `make lint-harness`, and `pty-host` clippy all pass.
- `attn-foundation --doc display_reason` (4/4 compile-fail doctests) and targeted tests across `attn-links` (4 bridge tests), `attn-terminals`, `pty-host`, `attn-harness`, `attn-git` (including `git::corpus::each_scenario_gets_the_answers_of_go`), `attn-store`, `attn-testworld` (`a_clone_that_fills_the_disk_ends_the_run_as_failed`, confirmed red before fix and green after), `cli/attn` (2 tests), `attn-app --test wire` (5 tests), and Go wire tests (`TestAReviewCheckoutRetriesUntilItsFailureSaves`, `TestTheRoutineCommandsRefuseWhatTheyCannotDo`) all pass.

## Reviews

- `verify-harness`: `make lint-harness` clean; independent fresh reader flagged `Failure.{no_model, not_sent}` (approved by user in ask `a-dnef3s` and recorded in `docs/internal/harness-contract.md`) and `mobile/core/src/chat/failure.ts` (explicitly kept out of scope by Orchestrator, preserving existing texts).
- `verify-docs`: `docs/internal/harness-contract.md` entry verified concise, single-home, parallel with existing entries, no contradictions.
- `verify-tests`: all added/updated tests adhere to `docs/internal/testing.md` and `write-test`.
- Orchestrator review (`n-0sa946`, `n-ggt3k5`, `n-rv49sm`): all findings addressed and approved before `land`.
