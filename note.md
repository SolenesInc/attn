# Port broken-running-module wire test to Rust and update module show assertion (`s-g5r426`)

## Summary
- Follow-up repair for main CI run `52640532263` (`Daemon (7)`): `b898005049` fixed `run_module_show` so a running version that fails to load reports its problems in `module show` instead of failing the command, breaking the old Go assertion at `internal/daemon/module_source_wire_test.go:923`.
- Ported `TestABrokenRunningModuleFailsAloneAndRecoversWithSavedData` to `rust/attn-testworld/tests/wire/module_api.rs` (`a_broken_running_module_fails_alone_and_recovers_with_saved_data`) asserting the fixed `module show` behavior, and deleted the Go copy and its `scripts/rust-target-tests` line per `docs/internal/testing.md` (keeping `changeStoredFile` for `module_unfinished_command_wire_test.go`).

## Verification
- Planted bug proof (`Store::sources` propagating one broken module's error instead of isolating it):
  - Go test failed: `module_source_wire_test.go:911: still awaiting module_sources after fakeagent.HangGuard=1m0s` (`--- FAIL: TestABrokenRunningModuleFailsAloneAndRecoversWithSavedData`)
  - Rust port failed: `thread 'module_api::a_broken_running_module_fails_alone_and_recovers_with_saved_data' panicked at attn-testworld/src/watched.rs:34:17` (awaiting `module_sources`)
- Reverted planted bug; `./scripts/testworld.sh a_broken_running_module_fails_alone_and_recovers_with_saved_data` passed in 0.36s; `cargo fmt`, `cargo clippy -p attn-testworld --test wire -D warnings`, and `make lint-go` passed.
