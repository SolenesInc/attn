The native desktop workspace now enforces the same strict Clippy lint set as the Rust daemon, and the disallowed-method allowlist check guards `#[expect]` attributes alongside `#[allow]`.

Until now, the native workspace only denied `clippy::disallowed_methods`, leaving `clippy::all`, `print_stdout`, `todo!`, `unimplemented!`, unreasoned `#[allow]` attributes, and three time APIs (`SystemTime::elapsed`, `tokio::time::Instant::now`, `tokio::time::sleep`) unchecked. The allowlist script (`scripts/native-clippy-allows`) also only scanned for `allow(...)`, so converting waivers to `#[expect(...)]` would have left them unpoliced.

With this change:

- The native workspace inherits `clippy::all`, `allow_attributes`, `allow_attributes_without_reason`, `print_stdout`, `todo`, and `unimplemented` as denied lints, while allowing `type_complexity` and `too_many_arguments` at the workspace level so UI view builders do not carry 48 boilerplate waivers.
- Every surviving suppression across the native crates uses `#[expect(..., reason = "...")]` (or `#![expect(..., reason = "...")]` for module-wide doors and Objective-C `define_class!` delegate modules), and 20 dead `allow` attributes (16 `unsafe_code`, plus dead `type_complexity`, `dead_code`, `large_enum_variant`, `arc_with_non_send_sync`, and an empty test module) are removed.
- `scripts/native-clippy-allows` matches both `allow(...)` and `expect(...)` (without false-matching `.expect(...)` method calls) and keeps the 17-entry allowlist in `native/clippy-allows.tsv` in sync.
- `attn-tile-mobile`'s board tests now read `CARGO_MANIFEST_DIR` at runtime instead of compile time so remote `kiln` builds resolve the built-in draw module files on the local checkout.

Trade-off: `clippy::unwrap_used` is intentionally left for the follow-up unit (`s-rstsfr`) that clears the remaining production `.unwrap()` calls first.
