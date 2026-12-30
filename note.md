# Match debug `attnd` profile options between landings and CI

Part of `s-3qy7td` (plot `s-vr96ky`, "GitHub runners ask for builds of approved branches").

## Changes

- Moved `CARGO_PROFILE_DEV_DEBUG=none` and `CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=none` from `.github/workflows/ci.yml` (`daemon-build`) into the `rust-attnd` `debug` recipe in `scripts/lib/rust-build-store.sh` so landings and CI's `Daemon build` produce the same kiln request environment and build-store key. Chose `debug = none` over `line-tables-only` because both `scripts/test-go.sh` and `.github/actions/share-built-attnd` already strip `attnd`, `debug = none` cuts the unstripped binary from ~685 MB to ~375 MB and CI compile from 187 s to 175 s (2026-12-27 receipt), and `rust/Cargo.toml` stays on `line-tables-only` so agents' own `cargo build` is unchanged.
- Unset `CARGO_INCREMENTAL` in `kiln_try_provide` (`scripts/lib/rust-build-store.sh`) so GitHub's local incremental compile setting stays on GitHub's own `cargo_build` fallback and never leaks into kiln requests (also belt-and-suspenders for older kiln binaries).
- Extended `scripts/rust-build-store_test.sh` to guard debug vs release profile env, `CARGO_INCREMENTAL` stripping on kiln, and `CARGO_INCREMENTAL` preservation on local fallback.

## Verification

- `bash scripts/rust-build-store_test.sh`: `rust build store: OK`.
- Pre-landing `verify-tests` review: no findings.
- Pre-landing adversarial review: no findings.
