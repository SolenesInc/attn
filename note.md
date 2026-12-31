# Migrate chat, ask, model, and phone wire enums off legacy allowlist (Part 1/4)

Part 1 of 4 for seed `s-kd6drx` (plot `s-4jtjj9`, Wave 1 protocol enums ratchet).

## What changed

- Fixed `Display::fmt` in `wire_enum!` and `wire_scalar!` (`cli/protocol/src/wire_types.rs`) to use `Formatter::pad` so width and alignment format specifiers behave like `String`, with alignment tests in `cli/protocol/tests/wire_types.rs`.
- Removed 32 chat, ask, draft, model, phone, and quick-capture enum names from `scripts/rust-protocol-legacy-enums.txt` (102 remaining) and regenerated `cli/protocol/src/generated.rs`.
- Migrated all callers across `cli/`, `rust/`, and `native/` (including macOS-gated wire test `native/crates/attn-app/tests/wire/module_videos.rs`), removing duplicate enums (`FailureStep`, private `Choice`) and hand-written wire string-constant modules/consts.
- Preserved byte-identical wire JSON and SQLite storage (including `ChatFromKind::from_wire("bot")` in `rust/attnd/crew/src/bot_messages.rs`).

## Verification

- `make check-types`: ok (`diff ok`)
- `make check-protocol-rust` (default and `missing_as_zero`): ok (19 tests + 6 doc-tests each)
- `./scripts/generate-rust-protocol_test.sh`: ok
- `make check-cli`, `make check-rust`, `make check-native`: ok
- Verified macOS-gated wire tests (`module_videos.rs`, `video_player.rs`) compile cleanly on `origin/main` (`70c1998f32`)
- Named unit, Go-parity, `testworld` (8 wire tests), and `native` (6 wire tests) checks passed
- Reviewed and approved by the Wave 1 Orchestrator (`s-kd6drx`).
