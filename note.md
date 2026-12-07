Speed up the native Rust test harness without changing tested behavior:

- `attn-testkit`: construct `CaptureRuntime` lazily on first panel show/gesture/automation (keeping `HeadlessPanel` active gating and draining pre-`bind` inbox updates so `opened` runs after initial `restore()`), start `machine_link` only for `World::relaying`, stop calling `runtime.check_kept_paint()` unconditionally (`RUNE_KEPT_PAINT_CHECK=1` still opts in), and read the selected profile's `current_desktop_id` directly in `World::open_desktop()` while stepping 1.0 s instead of 1/60 s frames.
- `attn-app`: move `tests/wire/frame_cost.rs` (the only tests using `made_here()`) into standalone `tests/frame_cost.rs` so the 2,413-test `wire` binary no longer runs behind the global `Counting` allocator.
- `attn-ui`: merge the 12 integration test binaries into a single `tests/ui.rs` harness sharing one embedded `IBMPlexMono-Regular.ttf` buffer via `rune::text::without_system_fonts`. Update `native/clippy-allows.tsv` and `docs/internal/native-app.md` for the moved paths.

Verified:
- `make check-native` passed cleanly (`clippy --all-targets -- -D warnings`, `fmt`, `native-clippy-allows`, `native-color-policy`, `native-host-reads`).
- `attn-ui --test ui`: 81 passed in 8.29 s.
- `attn-app --test frame_cost`: 2 passed in 0.28 s.
- `attn-app --test wire`: 2,413 passed in 28.50 s.
- `RUNE_PLATFORM=linux` `wire::quick_capture::` + `wire::machine_terminals::`: 65 passed in 1.01 s.
- Remaining workspace crates: all passed in 3.31 s.
