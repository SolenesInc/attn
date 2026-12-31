# Migrate `SessionID` off legacy scalar allowlist and delete allowlist

Completes the second and final landing of `s-pv34tv` (following Landing 1 `fd01b848b5` for `TerminalID`): `SessionID` now generates as `wire_scalar!(SessionID);` across Rust (`cli/`, `rust/`, `native/`), and the temporary scalar allowlist (`scripts/rust-protocol-legacy-scalars.txt`) and all code/flags/tests/land-gate triggers serving it are removed.

```mermaid
flowchart LR
  TSP["main.tsp<br/>(unchanged)"] --> Gen["generate-rust-protocol.mjs<br/>(no allowlist)"]
  Gen --> Proto["cli/protocol/src/generated.rs<br/>wire_scalar!(SessionID)"]
  Proto --> CLI["cli/attn"]
  Proto --> Daemon["rust/ (attn-store, attn-schema, attnd)"]
  Proto --> App["native/ (attn-client, attn-app)"]
```

## What changed
- **Generator & ratchet cleanup:** Deleted `scripts/rust-protocol-legacy-scalars.txt`; removed `--legacy-scalars` and the alias branch from `scripts/generate-rust-protocol.mjs`, allowlist-only cases from `scripts/generate-rust-protocol_test.sh` (keeping the check that new scalars emit `wire_scalar!`), and the allowlist trigger from `scripts/land-gate.sh`.
- **Protocol & store boundaries:** Regenerated `cli/protocol/src/generated.rs` with zero Go, `main.tsp`, or `ProtocolVersion` diff. Extended `WireScalar` to `SessionID` in `rust/attn-store/src/sql.rs` (`optional_scalar`, `filled_scalar`, `scalar_value`, `scalar_column`), added workspace dep `attn-protocol` to `rust/attn-schema/Cargo.toml` for `Node.tile_session_id`/`Pane.session_id`, and migrated call sites across `cli/`, `rust/`, and `native/`.
- **Rebase onto `origin/main` (`f18b550c83`):** Clean rebase with zero conflicts and no extra wrap/unwrap edits required in newly landed code.

## Verification
- `make check-types`, `make check-protocol-rust` (default + `missing_as_zero`), `scripts/generate-rust-protocol_test.sh`, `make lint-harness`, `make check-cli`, `make check-rust`, `make check-native`
- `attn-store` `the_store_answers_as_go_does`, 5 named `attn-testworld` wire tests (session ledger, close/exit, delegation, outpost, chat), 3 named `native` `attn-app` wire tests (desktops, ledger, delegation routing)
- Independent Orchestrator review on `545eb74bad` (0 P0/P1 findings)
