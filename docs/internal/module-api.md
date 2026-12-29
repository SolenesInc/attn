# Module API

Each module's `module.toml` takes an optional whole-number `api` key, `1` or higher. A manifest with no `api` line targets `1`.

attn supports module APIs from an oldest version to a newest version (today `1` to `1`), declared in `internal/protocol/schema/main.tsp` and read by the home daemon. Changing those versions changes `PROTOCOL_VERSION` (`internal/protocol/protocol_version.go`), and the desktop app refuses a home whose protocol version differs (`native/crates/attn-client/src/link.rs`). Because a connected desktop app always supports the same module APIs as its home, only the home compares `api`.

## What counts as the module API

A change to any of these surfaces is a module API change:

- **`module.toml` keys and values**: `rust/attn-modules/src/modules/manifest.rs` (and `internal/modules/manifest.go` for the shared fixtures).
- **Luau API and types**: `internal/modules/attn.d.luau`, the `Session` and referenced protocol types appended by `internal/modules/guide.go` and `rust/attn-modules/src/modules/guide/generated.rs`, and the screen runtime under `native/crates/attn-tile/src/` (`@rune/ui`, `@attn/store`, and `attn.*`). Renaming a field on `Session` or a type it reaches changes the module API even when wire clients still compile.
- **attn's own data and actions**: `store.of("attn")` data in `native/crates/attn-app/src/module/app_data.rs` and `rust/attnd/phones/src/home_gateway_card_data.rs`, and `attn.run` actions in `native/crates/attn-app/src/module/commands.rs`.
- **Module program stdio protocol**: the JSON lines a module program reads and writes in `rust/attnd/modules/src/module_programs.rs` (`put`, `remove`, `changes`, `get`, `event`, `run`, and `surface` frames, documented in `internal/modules/programs.md` and `internal/modules/surface.md`).

Standalone surface catalog discovery stays separate: a program queries supported node kinds with `{"hello": 1}` (`internal/surface/catalog/`). A build with no author-facing change needs no module API bump.

## Raise the newest version for an addition

Raise the newest supported version when you add a module API feature that a module may depend on. Leave the oldest supported version alone so existing modules keep running without changing `module.toml`.

1. Raise the newest module API version in `internal/protocol/schema/main.tsp` (for example from `1` to `2`, so attn supports `1` to `2`).
2. Raise `HOME_GATEWAY_API_VERSION` in `internal/protocol/schema/home_gateway.tsp`.
3. Update `rust/attnd/phones/src/home_gateway_cards.rs` so the home sends `gone` to phones below that gateway version for modules whose `api` needs the new module API. Older phones then keep the chat card's fallback text with no change on the phone.
4. Run `make generate-types` so `PROTOCOL_VERSION` and the Home Gateway types update together.
5. Update the author guides (`internal/modules/guide.md`, `luau.md`, `programs.md`, `surface.md`, and `attn.d.luau`) for what the new version adds.

## Retire the oldest version for a breaking change

Raise the oldest supported version only when you remove or break an older module API contract. After an attn update, the home refuses modules that need the retired version (including folders with no `api` line, which count as `1`) and keeps their folder files, version history, and saved data intact.

1. Update every built-in module under `internal/modules/builtin/` that still depends on the retired version, and set its `api` to a supported version.
2. Raise the oldest module API version in `internal/protocol/schema/main.tsp` (for example from `1` to `2`, so attn supports `2` to `4`).
3. Run `make generate-types` so `PROTOCOL_VERSION` updates and the daemon and desktop app stay in step.
4. Update the author guides to remove the retired behavior.

## Verify a version change

Run these checks before landing a change to the supported module API versions:

- **Generated types and protocol version**: run `make check-types` and `make check-home-gateway-compat`. Confirm that `internal/protocol/protocol_version.go` changed so a desktop app and a home with different supported versions cannot connect.
- **Store acceptance and refusal**: in `rust/attn-modules`, pass the new supported versions to `Store` in tests. Verify acceptance at the oldest and newest versions and refusal (`unsupported_api`) above the newest version. When the oldest version is above `1`, also verify refusal below the oldest version for both an explicit `api` and a manifest with no `api` line. Confirm that refused scripts do not compile or run, refused programs do not start, and folder files, saved data, and any prior running version stay intact.
- **Diagnostics and phones**: verify `attn module ls`, `attn module show`, and the desktop tile notice for each mismatch direction. For an addition, verify that a phone below the new `HOME_GATEWAY_API_VERSION` receives `gone` for a module that needs the new API and keeps the chat card's fallback text on connect, update, and reconnect.
