# Close saved-path review gaps (`s-msbt4g`)

Closes the three follow-up gaps identified by the intent review (`s-9z7qce`) of plot `s-9z0ba3`:

1. **Direct unverified-path guard in `blood/rustguards` + checked local-path sites:**
   - Added `blood/rustguards/saved_paths.blood` refusing `.as_unverified_str()` / `.into_unverified_string()` passed directly into local file-reading calls (`LocalPath::here`, `Verdict::local`, `fs.*`, `fs::*`, `File::{open,create,create_new}`, `disk::*`, `canonical`, `normalized`, `canonicalize_path`, `eval_symlinks`, `canonical_runtime_path`, `read_repo_traits`, `repo_traits`), naming `Daemon::local_directory` and `LocalPath::saved_here(path, "why")` (0 allowlist entries needed across `rust/`).
   - Updated `ask_base_dir` (`rust/attnd/asks/src/commands_ask.rs`) to use `self.local_directory(&session).await` and `ask_callers_machine` (`rust/attnd/desktops_files/src/caller_paths.rs`) to target `self.session_place(&caller.session).await.outpost()` when taking the folder from the session row, with testworld regression tests for both in `rust/attn-testworld/tests/wire/outposts.rs`.
   - Routed leaf-crate local edges (`attn-session-monitor/src/{branch,conversation}.rs`, `attn-chats/src/chat/checkout.rs`) and `rust/attnd/conversations/src/session_reopen.rs:805` through `LocalPath::saved_here`.

2. **Typed `SavedPath` on `Ask.cwd`, `CrewMember.cwd`, and `ReopenWorktreeResult.cwd`:**
   - Updated `internal/protocol/schema/main.tsp` and `rust/attn-store/src/asks.rs`, regenerated types (`make generate-types`), removed unwrap/rewrap across `session_reopen_machine.rs` and `resume.rs`, and added wire JSON round-trip assertions in `cli/protocol/tests/saved_path_and_checkout.rs`.

3. **`attn-protocol` tests and compile-fail doctests in `land`:**
   - Added `make check-protocol-rust` (running `cargo test --locked -p attn-protocol` under default features and `--features missing_as_zero`, including all 6 compile-fail doctests), triggered via `beside_the_landing_tests` in `scripts/land-gate.sh` on `cli/protocol/`, `internal/protocol/schema/`, or `scripts/generate-rust-protocol.mjs` changes (29.1 s warm rebuild / 6.6 s cached, running in parallel with `check-native`, `check-rust`, `check-go`, and `landing-tests`).

## Verification

- `./scripts/blood test rustguards` (7/7 passed), `./scripts/blood run --release rustguards.main` (2108 files, 0 violations), `make check-blood` (52/52 passed)
- `./scripts/testworld.sh home_caller_naming_outpost_session_without_folder` (0/2 failed before fix -> 2/2 passed in 0.87 s after fix)
- `make check-types` (`diff ok`), `make check-protocol-rust` (19 tests + 6 compile-fail doctests passed under both feature sets; temporary `pub CheckoutInspection.exists` fails doctest with exit 101), `bash scripts/land_test.sh` (`landing fast gate: OK`)
- `make check-cli`, `make check-rust`, `make check-native`, `make check-go GO_PACKAGES="./cmd/attnd ./internal/daemon ./internal/protocol"` (all ok)
- Independently reviewed and confirmed by Orchestrator (`caa575df-3fb3-4a69-a819-bc3991cfec43`) on `b8efd631fa`.
