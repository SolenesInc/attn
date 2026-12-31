Unit 1 of plot `s-9z0ba3` (seed `s-kj93xj`):

- Declared `scalar SavedPath extends string;` in `internal/protocol/schema/main.tsp` and typed all F3 protocol saved-path fields (plus inherited `ListedSession.directory`).
- Added `SavedPath` (`cli/protocol/src/saved_path.rs`, transparent serde JSON, no `Deref`/`AsRef<Path>`/`trim() -> &str`) and `PathPresence` / `CheckoutInspection::{new, presence}` (`cli/protocol/src/checkout.rs`).
- Updated `scripts/generate-rust-protocol.mjs` to emit `SavedPath` references and `pub(crate)` `CheckoutInspection.{exists, is_directory}`, and regenerated Go/Rust protocol outputs.
- Replaced `ConversationRef.dir_missing: bool` with typed `DirMissing` (`Present`, `Missing(CheckedMissing)` built only via `from_verdict` / `from_verdict_or_error`, `PendingWorktreeRestore`) in `rust/attn-harness/src/harness.rs`.
- Updated Go, Rust, CLI, and native callers while keeping `scripts/rust-saved-paths` passing for Unit 2 (`s-nmb98g`).
- Verified by wire JSON parity tests (`cli/protocol/tests/saved_path_and_checkout.rs` under default and `missing_as_zero`), compile-fail doctests in `attn-protocol` (6) and `attn-harness` (2), `attn-git` checkout Go parity test, `attn-adapters` plugin test, targeted Go protocol/checkout wire tests, `make check-types`, `make check-cli`, `make check-native`, `make check-rust`, `make lint-go`, and `scripts/rust-saved-paths` (+ test).
- Reviewed and approved pre-land by the plot Orchestrator (`s-kj93xj`, approved at `1110b5003b` and rebased onto `origin/main` at `67dba0277f`).
