# Fix bot page UTF-8 marks, unsaved drafts on reload, and ui.field focus keys

## Summary
- Use `utf8.codepoint`/`utf8.char` in `internal/modules/builtin/bots/page.luau` `mark_initial` and `to_ascii_lowercase()` in `native/crates/attn-app/src/sidebar/bots.rs` `mark_color` so page and sidebar marks agree on non-ASCII bot names (e.g. `Örjan`).
- Seed `doors.fields` in `native/crates/attn-tile/src/host.rs` before top-level start/restart so module scripts calling `attn.text(key)` on reload see persisted field drafts, give each `ui.field` inner `TextInput`/`TextArea` a unique `{shown_as}.input` key in `native/crates/attn-tile/src/nodes.rs` so sibling fields on a screen do not collide on focus, and avoid clobbering kept field drafts in `page.luau`'s `sync_from_bot` (using `task.defer` for `schedule_sync`).
- Added Wire tests in `native/crates/attn-app/tests/wire/bots.rs` verifying non-ASCII mark agreement and that unsaved edits in Name, Description, and Instructions survive a script restart.

## Verification
- `cd native && cargo test --locked -p attn-tile` (84 passed)
- `cd native && cargo test --locked -p attn-app --test wire -- wire::bots:: wire::module_` (70 passed)
- `./native/target/debug/attn-module-check internal/modules/builtin/bots bots` (exit 0)
- `make check-native` (exit 0)
