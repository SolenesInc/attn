## Why

Finish Slice 4 of `attn-s-own-views-become-modules` (`s-vdfc35`): move the four reference tiles (`board`, `motion`, `game`, `paint`) to module screens using the D43 `@attn/attn` primitives agreed with the modules Pathfinder (`4c80ade1`), migrate `about` and `pull-requests` onto D42 `SetBuiltInGate`, and update the `drive-attn` feature map. Views and the view language remain untouched until child 5 (`s-8kx7mv`).

## Changes

- **Built-in module gating (D42):** Gate `about` and `pull-requests` through `Store.SetBuiltInGate` with `d.surfacesRefusal` (`internal/daemon/{daemon.go,module_source.go,ws_settings.go}`), remove `surfaceBuiltIns` / `SurfaceBuiltIns()` from `internal/modules/store.go`, keep `s.surfaces` for plugin modules with `BuiltIn(name)` precedence, and assert `surfaces_enabled` refusals on `show`/`edit`/`new` in `internal/daemon/module_source_wire_test.go`.
- **`@attn/attn` & module-screen primitives (D43):**
  - `attn.canvas(key)` (`native/crates/attn-tile/src/doors.rs`) and module `ui.canvas({ key, onPointer })` (`native/crates/attn-tile/src/nodes.rs`): required unprefixed key for canvas lookup, prefixed element key, view `draw` prop stays view-only.
  - `attn.everyFrame(on)` + exported `frame(dt)` (`doors.rs`, `host.rs`): rebuilds parts only when `frame` returns `true` for module screens (`nil`/`false` quiet; views unchanged); `attn.run` refused from `frame`.
  - `attn.keyHeld(name)` (`doors.rs`): case-insensitive held-key check for bound `ui.keys`, cleared on focus loss and hide.
  - Exported `reappear(away)` (`host.rs`): called when a hidden module screen is shown again with seconds away (not on initial mount, no-op when omitted, refuses `attn.run`).
- **Reference modules:** Added `examples/modules/{board,motion,game,paint}/{module.toml,<name>.luau}` with no `@attn/tile`, explicit `ui.keys` keys, full key/command parity, and `game` saving `best` via `data.put` on the next user press (O19).
- **Docs & feature map:** Documented `Canvas`, `attn.canvas`, `attn.everyFrame`, `attn.keyHeld`, `reappear`, and `ui.canvas({ key, onPointer })` in `internal/modules/{attn.d.luau,luau.md}` and updated `.agents/skills/drive-attn/features/{home,modules,pull-requests,settings}.md`.

## Verification

- `./scripts/test-go.sh --packages ./internal/modules` (includes `TestExampleModuleManifestsParse` and `TestModuleGuidesStayConcise`)
- `./scripts/test-go.sh --packages -run "TestSurfaceBuiltInModulesAppearOnlyWhileSurfacesAreOn|TestHomeDesktopUsesBuiltInModulesWhenViewsAreOffAndSurfacesAreOn|TestAGatedBuiltInModuleShowsOnlyWhileItsFeatureIsOn|TestDeclarativePluginManagesModulesOverridesAndGating" ./internal/daemon`
- `make lint-go`
- `cd native && cargo fmt --all --check && cargo clippy -p attn-tile --tests -- -D warnings`
- `cd native && cargo test -p attn-tile` (77/77 passed: `screens`, `surfaces`, `tiles`, unit tests)
- `cd native && cargo test -p attn-app --test wire module` (60/60 passed)
- Pre-landing adversarial review (`finding.md`, `verify-tests`, `verify-prompts`, `verify-docs`) caught 3 P1 doc inaccuracies (`16` vs `4` canvases, `[[modules]]` keys/test paths, Home desktop entry points in `home.md`), all fixed before landing.
