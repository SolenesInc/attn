Trim 984 `#[test]` attributes (990 runtime tests) across `native/crates/attn-ui/tests/ui/` and `native/crates/attn-app/tests/wire/` under the updated testing policy (`docs/internal/testing.md`):

- `attn-ui/tests/ui/` (81 -> 19 tests, -62): delete 5 whole visual-geometry rule files (`board_rules`, `chat_rules`, `desk_rules`, `reading_rules`, `tile_rules`) and 41 pixel/ring/scheme/narrow-width rules across 5 partial files, keeping 19 keyboard, focus, disabled-control, accessibility-role, scroll, untrusted-text escaping, and zero-idle-repaint contracts.
- `attn-app/tests/wire/` (2,413 -> 1,485 runtime tests, -928 runtime / -922 `#[test]` attributes; `frame_cost` holds the 2 allocation tests): delete 16 whole cosmetic/theme/geometry/logo/changelog files (`colors`, `dock`, `harness_logos`, `shelf_entries`, `sidebar_width`, `terminal_fork_offer`, `terminal_stale_build`, `tile_overlays`, `title_bar`, `whats_new`, `wide_blocks`, `garden/{look,pictures,scale}`, `settings/{costs,harnesses}`), trim `callouts.rs` (12 -> 2, retaining cross-profile refusal and non-stealing focus while typing), and remove 857 narrow-window, color/theme, animation/nudge, cosmetic copy/tooltip/escape-alias, and cross-file duplicate tests across 110 partial files.
- Prune 474 newly dead helper declarations, 153 unused imports, 2 unused enum variants (`Failure::WriteError` in `notebook/saves.rs`, `Stroke::{Pressed,Shifted}` in `review.rs`), unused `wire.rs` finder helpers, and demote `settings::analytics` visibility.
- Update `docs/internal/native-app.md` (remove deleted `wide_blocks.rs` sentence) and 6 `.agents/skills/drive-attn/features/*.md` files.

Verified:
- `make check-native` passed cleanly (`clippy --all-targets -- -D warnings` in 6.55 s, zero warnings).
- `attn-ui --test ui`: 19 passed in 2.12 s (down from 8.29 s after Slice 9 merge).
- `attn-app --test wire`: 1,485 passed in 19.92 s (down from 28.50 s after Slice 9 harness speedup).
- `attn-app --test frame_cost`: 2 passed in 0.29 s.
- `RUNE_PLATFORM=linux` Linux-branching wire modules passed cleanly.
- `./scripts/check-agent-docs` passed.
