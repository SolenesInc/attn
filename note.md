Migrate eight high-value protocol enums off `scripts/rust-protocol-legacy-enums.txt` into generated `wire_enum!` Rust types and delete their hand-written duplicates.

### Changes
- Removed `AskQuestionKind`, `AttachmentOwnerKind`, `ChatFailureKind`, `NotificationSeverity`, `OutpostReach`, `OutpostState`, `PeerTurn`, and `Refusal` from `scripts/rust-protocol-legacy-enums.txt` and regenerated `cli/protocol/src/generated.rs`.
- Deleted hand-written duplicates: `attn_garden::profiles::Code` (replaced with `ProfileErrorCode`, removing `wire_profile_error_code`), `attn_links::bridge::conn::State` (replaced with `OutpostState`), `attn_store::notifications::NotificationSeverity` (replaced with `NotificationSeverity` + `normalize_notification_severity`), and the reach constants in `rust/attnd/base/src/machines/outposts.rs`.
- Kept `attn_harness::chatlog::FailureKind` as a closed `Copy` domain type, converting at `Failure::wire`/`Failure::of_wire`.
- Zero changes to wire JSON, SQLite encodings, Go files, `.tsp` schemas, or `ProtocolVersion`.

### Checks & Review
- Verified with `make check-types`, `make check-cli`, `make check-rust`, `make check-native`, `./scripts/generate-rust-protocol_test.sh`, and targeted named tests across `cli/protocol`, `attn-harness`, `attn-garden`, `attn-links`, `attn-store` (including `the_store_answers_as_go_does`), `attn-testworld` (6 wire tests including outpost sync), and `attn-app` (4 wire tests).
- Reviewed and approved by the Wave 1 Orchestrator (including independent adversarial reader, zero P0/P1 findings, plus additional Go/Rust/native wire tests).
