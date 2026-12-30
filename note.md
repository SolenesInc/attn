## Summary

Tighten workspace lints across `rust/`, `native/`, and `cli/` (Unit 7 of plot `s-183t73`, seed `s-xf556j`):

- **`rust/Cargo.toml`**: denied `unsafe_op_in_unsafe_fn`, `clippy::allow_attributes`, and `clippy::allow_attributes_without_reason`. Zero `unsafe_op_in_unsafe_fn` diagnostics surfaced; all 4 proc-macro `#[allow]` emits in `rust/attnd/macros/src/lib.rs` pass clippy.
- **`rust/` attribute migration**: migrated all non-test and test `#[allow(...)]` attributes (plus 2 unreasoned `#[expect(...)]`) to `#[expect(..., reason = "...")]` with lint-specific reasons, pruned unfulfilled lint expectations, removed the unused `SessionTile` re-export and `#[expect(unused_imports)]` from `rust/attn-store/src/profiles.rs`, kept `#[cfg(test)]` directly adjacent to `mod tests {` via inner `#![expect(...)]` for `harnesslint`, and moved shared `tests/world/mod.rs` `dead_code` expectations onto the 6 `mod world;` imports that use a subset of helpers.
- **`scripts/generate-rust-home-gateway.mjs` & `rust/attn-links/src/homegateway/generated.rs`**: replaced `#![allow(deprecated, clippy::new_without_default, clippy::should_implement_trait)]` with `#![expect(deprecated, reason = "generated home gateway schema types")]`.
- **`native/Cargo.toml` & `cli/Cargo.toml`**: denied `unused_must_use` and `unfulfilled_lint_expectations` (keeping `scripts/native-clippy-allows` intact and leaving `allow_attributes` disabled in `cli/`).

## Verification

- `make lint-harness`, `make check-rust`, `make check-native`, `make check-cli`, `make check-types`, and `cd rust && cargo clippy --locked --target aarch64-apple-darwin --workspace --all-targets -- -D warnings` all passed with 0 warnings on `4d05344ce8` (and `make check-rust` re-run on `4f3dc16183` after rebase onto `3936bff4ea`).
- C19 negative probes verified temporarily (and reverted to a clean tree): unreasoned `#[allow(dead_code)]` fails in `rust/`, and stale `#[expect(dead_code, reason = "...")]` fails in `rust/`, `native/`, and `cli/`.
- Reviewed and approved by the Orchestrator (`771501bf-c895-4561-985b-f82b98ea9cc8`) on `s-xf556j` (C18 and C19 confirmed).
