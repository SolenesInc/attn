# Migrate modules, tiles, layout, settings, launch, terminals, callouts, and vents wire enums (Part 2/4)

Part 2 of 4 for seed `s-kd6drx` (plot `s-4jtjj9`, Wave 1 protocol enums ratchet).

## What changed

- Removed 31 enum names (`BroutFormat`, `CalloutAnchor`, `ClientKind`, `CommandOutcome`, `CopyTable`, `DesktopKind`, `LaunchDesktopKind`, `LaunchStepKind`, `LaunchStepState`, `LayoutDockEdge`, `LayoutPaneKind`, `LayoutSplitDirection`, `ModuleAt`, `ModuleCommandOutcome`, `ModuleMakerKind`, `ModuleOriginKind`, `ModulePlace`, `ModuleProgramState`, `ModuleProgramStatus`, `ModuleProgramWhen`, `OnboardingAction`, `OnboardingPath`, `SettingScope`, `TerminalDirection`, `TerminalReadMode`, `TerminalWaitUntil`, `TileAction`, `TileMethodEffect`, `TileRefusal`, `VentKind`, `VentSend`) from `scripts/rust-protocol-legacy-enums.txt` (71 remaining) and regenerated `cli/protocol/src/generated.rs`.
- Migrated all callers across `cli/`, `rust/`, and `native/` (including macOS-gated wire tests `module_videos.rs` and `video_player.rs`), removing hand-written wire string constants and preserving exact wire JSON and SQLite behavior (including `LayoutPaneKind::from_wire("shell")` in `native/crates/attn-app/src/cold.rs`).

## Verification

- `make check-types`, `make check-protocol-rust` (both modes), `./scripts/generate-rust-protocol_test.sh`, `make check-cli`, `make check-rust`, `make check-native`: ok
- Verified macOS-gated wire tests (`module_videos.rs`, `video_player.rs`) compile cleanly
- Named CLI (2), Go-parity (`attn-garden`, `attn-store`), `testworld` (5 wire tests), and `native` (6 wire tests) checks passed
- Reviewed and approved by the Wave 1 Orchestrator (`s-kd6drx`).
