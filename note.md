Migrate `SessionKind` and `SessionState` wire enums off `scripts/rust-protocol-legacy-enums.txt` (Part 2 of `s-hrmkgw`).

### Changes
- Removed `SessionKind` and `SessionState` from `scripts/rust-protocol-legacy-enums.txt` and regenerated `cli/protocol/src/generated.rs`.
- Migrated all CLI, Rust daemon/store/harness/monitor/adapters/chats/testworld, and native app callers to `attn_protocol::SessionKind` and `attn_protocol::SessionState`.
- Removed hand-written `SESSION_KIND_*` and `SessionState` string constants (`attn-foundation/src/protocol.rs`, `attn-garden/src/crew.rs`, `attn-harness/src/sessionstate.rs`, `attnd/base/src/machines.rs`, and local copies in `parties.rs`, `phone_push_note.rs`, `harness_events.rs`, `session_liveness.rs`, `recovered_evidence.rs`).
- Preserved wire JSON, SQLite lossless `from_wire` reads, empty `SessionKind` = `terminal` defaults, and distinction between `SessionState::Unknown` and `SessionState::Unrecognized("")`.

### Verification
- `make check-types`, `make check-protocol-rust`, `./scripts/generate-rust-protocol_test.sh`, `make check-cli`, `make check-rust`, `make check-native`
- Targeted tests in `attn-foundation`, `attn-garden`, `attn-harness`, `attn-store`, `attn-session-monitor`, `scripts/testworld.sh`, and `native` (`attn-app --test wire`)
