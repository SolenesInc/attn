## Summary

Replaced `module pull`, `module push`, and `.attn-pull` with `Origin`-tracked versions and explicit `module install` (Git URL with optional `--ref` or local folder on home/outpost), `module update`, `module reload`, `module fork`, and offline Git `module restore`, using the shared Git fetcher (`Daemon::git_source_cloner`) and `s-k04kxk` wording verbatim (`s-wndsg3`, part of `s-9tnsqg`).

## Changes

- **Store & plugins (`rust/attn-modules`)**: Added `Origin` (`Git` / `Folder`) with `Origin::same_source` (deduplicating on content hash + source without `commit`), replaced `pull`/`push`/`.attn-pull`/`stale_pull` with atomic `Store::commit` and `Store::export_running`, extended `Store::restore` to restore forked Git modules offline to their newest Git-sourced version, and added cross-kind `module.toml` / `attn-plugin.toml` repository refusals.
- **Daemon, protocol, catalog, CLI, native client**: Replaced `module pull`/`push` across `internal/protocol/schema/main.tsp`, `internal/catalog/content/module.yaml`, `rust/attnd/modules`, `cli/attn`, and `native/crates/attn-client` (`ModuleSource.origin` stored without restarting screens when files stay identical). Deleted `internal/modules/copy.go` and updated guides, prompts, `values.json`, and `drive-attn` maps.
- **Tests**: Ported the 6 Go `pull`/`push` tests to `rust/attn-testworld/tests/wire/{module_lifecycle,plugin_modules}.rs` (with paired planted-bug proofs), removed the obsolete Go tests and their `scripts/rust-target-tests` entries, and added full Git, folder, outpost CLI + MCP tool, cross-kind, offline reload, fork, undo, and restore wire tests.

## Verification

- `make check-types`, `make lint-go`, `make lint-harness`, `./scripts/check-agent-docs`, `cargo fmt --all --check`, and `cargo clippy --locked --all-targets -- -D warnings` on all touched crates.
- Targeted `rust/attn-modules`, `rust/attn-network` (`values`), 37 named `scripts/testworld.sh` wire tests, and targeted Go helper/guide tests.
- Isolated non-production instance run (`c189-wndsg3`) exercising the full CLI + daemon lifecycle (`new`, `install`, `update`, `reload`, `fork`, `undo`, offline Git and built-in `restore`, `remove`, `ls`, `show`, and cross-kind refusals).
- Reviewed by the Orchestrator of `s-78wh6z`; all 5 findings addressed in commit `e7d00ee929` and approved to land.
