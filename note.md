## What changed

- Classified `ConnError::Ended` (unexpected EOF while awaiting an RPC reply) with `Kind::BrokenConnection` in `rust/attn-terminals/src/ptybackend/error.rs`, matching `ErrorKind::UnexpectedEof` in `Error::from_io`.
- Updated `internal/testworld/terminals_host.go` to close the one-shot `MethodInfo` connection while a fake terminal is stalled instead of returning an `ERR_IO` prose message (`"terminal <id> is temporarily unavailable"`).
- Added `ConnError::Ended` assertions to `ptybackend::error::tests::classification_survives_rewritten_english_text`.

## Why

Commit `cb4c03e8f5` replaced text matching (`has_text`) in `is_transient_recovery_error` with typed `Kind` checks. Because `terminals_host.go` returned stalled `MethodInfo` as an untyped `ERR_IO` error, `recover_session` quarantined the registry file (`reason=rpc_unavailable`) and returned `Recovered::Failed` instead of `Recovered::Missing`, breaking `TestServedTerminalsAreAPTYHostToTheDaemonsBackend`, `TestARestartKeepsAWorkingAgentWhoseTerminalDoesNotAnswer`, and `TestARestartRemovesASessionWhoseCloseItCutWhenItsTerminalNeverAnswers`.

## Verification

- Reproduced all 3 failures on `eff53db55e` (0/1 each) and confirmed all 3 pass on `2703fb4678` (parent of `cb4c03e8f5`, 1/1 each).
- Verified on the fix commit:
  - `cargo test --locked -p attn-terminals classification_survives_rewritten_english_text` (PASS)
  - `./scripts/test-go.sh --packages -count=1 -v -run '^TestServedTerminalsAreAPTYHostToTheDaemonsBackend$' ./internal/ptybackend` (PASS, 0.80s)
  - `./scripts/test-go.sh --packages -count=1 -v -run '^TestARestartKeepsAWorkingAgentWhoseTerminalDoesNotAnswer$' ./internal/daemon` (PASS, 3/3 subtests, 6.86s)
  - `./scripts/test-go.sh --packages -count=1 -v -run '^TestARestartRemovesASessionWhoseCloseItCutWhenItsTerminalNeverAnswers$' ./internal/daemon` (PASS, 2.79s)
  - `make lint-go` and `cargo fmt --manifest-path rust/Cargo.toml --check` (PASS)
- Pre-landing review: `verify-tests` and Design & Machinery reviewers caught that an initial `ERR_TEMPORARILY_UNAVAILABLE` wire code was test-only protocol surface; replaced it with `ConnError::Ended` -> `Kind::BrokenConnection` and transport EOF on stalled `MethodInfo`.
