# Add CommandError ratchet (catalog vs catalog_legacy) verified by tests/features.rs

Unit 1 of Wave 4 (`s-5j3rvh`, seed `s-7npr4k`). Adds structured `CommandError` (`Refusal`, `Retryable`, `Internal`; `String` code until Unit 2 adds `RefusalCode`) without `From<String>`, `From<&str>`, or blanket `From<Box<dyn Error>>`; updates `Then::answer` and `Then::teach` to encode JSON for both `CommandError` and `HandlerError`; splits `Features::catalog` (`CommandError`) and `Features::catalog_legacy` (`HandlerError`), mechanically renaming all 242 existing sites (251 registered specs including macros) across 60 files via `rename-catalog-legacy.py`; gates `CommandError::from_legacy` in `rust/clippy.toml`; and locks `legacy_catalog_commands` against sorted `rust/attnd/testdata/legacy_catalog_commands.txt` via `attnd registered-features` in `rust/attnd/tests/features.rs`.

`Features::catalog` and `CommandError` have no production caller yet; pilot command migrations in `s-xgwt5a` (Wave 4 Unit 3) will be the first production callers.

## Checks

- `make lint-harness`: ok
- `make check-rust`: ok (`feature-drift`, `attnd-unit-tests`, `attnd-crates`, `saved-paths`, `rustfmt`, workspace `clippy -D warnings`)
- `cargo test --locked -p attn-foundation --doc CommandError`: 1 positive + 3 `compile_fail,E0277` passed
- `cargo test --locked -p attn-foundation --test command_error`: 3/3 passed
- `cargo test --locked -p attn-foundation --test values`: 6/6 passed
- `cargo test --locked -p attnd --test features`: 3/3 passed (plus negative proofs in throwaway worktree confirming failure on stale allowlist entry, new `f.catalog_legacy` command, and un-expected `CommandError::from_legacy`)
- `cargo test --locked -p attn-asks --test texts reading`: 1/1 passed

## Review

- Adversarial review by Wave 4 Orchestrator (`fd2bf575-82f0-4215-b16f-adb2150bc6dc`): confirmed two simplifications (removed duplicate `into_refusal` in favor of `to_refusal`, removed unneeded `sealed` module on `EncodeError`), both applied and re-verified on `8bb7782bf6`.
- `verify-tests`: no findings.
- `verify-harness`: no findings (`make lint-harness` ok; only mechanical `command::typed` -> `command::typed_legacy` rename in `rust/attn-adapters/src/codex/harness.rs`).
