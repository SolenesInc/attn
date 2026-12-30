# Module API

`module.toml` takes an optional whole-number `api` key (`1` or higher; defaults to `1`).

attn supports a range of module API versions (currently `1` to `2`), declared in `internal/protocol/schema/main.tsp` and checked by the home daemon. Changing that range changes `PROTOCOL_VERSION` (`internal/protocol/protocol_version.go`), and the desktop app refuses a home whose protocol version differs (`native/crates/attn-client/src/link.rs`). Because a connected desktop app always matches its home's module APIs, only the home checks `api`.

## What counts as the module API

A change to any of these surfaces is a module API change:

- **`module.toml` schema**: `rust/attn-modules/src/modules/manifest.rs` (and `internal/modules/manifest.go` for shared fixtures).
- **Luau API and types**: `internal/modules/attn.d.luau`, the `Session` and referenced protocol types appended by `internal/modules/guide.go` and `rust/attn-modules/src/modules/guide/generated.rs`, and the screen runtime under `native/crates/attn-tile/src/` (`@rune/ui`, `@attn/store`, `attn.*`). Renaming a field on `Session` or a reachable type changes the module API even when wire clients still compile.
- **attn's own data and actions**: `store.of("attn")` data in `native/crates/attn-app/src/module/app_data.rs` and `rust/attnd/phones/src/home_gateway_card_data.rs`, and `attn.run` actions in `native/crates/attn-app/src/module/commands.rs`.
- **Program stdio protocol**: the JSON lines in `rust/attnd/modules/src/module_programs.rs` (`put`, `remove`, `changes`, `get`, `event`, `run`, and `surface` frames, documented in `internal/modules/programs.md` and `internal/modules/surface.md`).

Standalone surface kind discovery stays separate: programs query supported kinds with `{"hello": 1}` (`internal/surface/catalog/`). Builds with no author-facing change need no API bump.

## Raise the newest version for an addition

Raise the newest supported version when adding a module API feature that a module may depend on, leaving the oldest version unchanged so existing modules keep running:

1. Raise the newest module API version in `internal/protocol/schema/main.tsp`.
2. Raise `HOME_GATEWAY_API_VERSION` in `internal/protocol/schema/home_gateway.tsp`.
3. Update `rust/attnd/phones/src/home_gateway_cards.rs` so the home sends `gone` to phones below that gateway version for modules requiring the new API (older phones then show the chat card's fallback text).
4. Run `make generate-types` to update `PROTOCOL_VERSION` and the Home Gateway types together.
5. Update `internal/modules/{guide,luau,programs,surface}.md` and `internal/modules/attn.d.luau`.

## Retire the oldest version for a breaking change

Raise the oldest supported version only when removing or breaking an older module API contract. After an update, the home refuses modules targeting the retired version (including manifests without an `api` line, which default to `1`) while keeping their version history and saved data intact:

1. Update every built-in module under `internal/modules/builtin/` that depends on the retired version and set its `api` to a supported version.
2. Raise the oldest module API version in `internal/protocol/schema/main.tsp`.
3. Run `make generate-types` so `PROTOCOL_VERSION` keeps daemon and desktop app in step.
4. Remove the retired behavior from the author guides.

## Verify a version change

- **Generated types and protocol version**: run `make check-types` and `make check-home-gateway-compat`. Confirm `internal/protocol/protocol_version.go` changed.
- **Store acceptance and refusal**: in `rust/attn-modules`, test acceptance at the oldest and newest versions and `unsupported_api` refusal above the newest. When the oldest version is above `1`, also test refusal below the oldest for both an explicit `api` and an omitted `api`. Confirm refused scripts do not compile or run, refused programs do not start, and saved data and any prior running version stay intact.
- **Diagnostics and phones**: verify `attn module ls`, `attn module show`, and the desktop tile notice for each mismatch direction. For an addition, verify that a phone below the new `HOME_GATEWAY_API_VERSION` receives `gone` for a module needing the new API and keeps the chat card's fallback text across connect, update, and reconnect.
