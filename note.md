Local `make` builds of the `attn` CLI no longer run full LTO on every pull. `cli/Cargo.toml` now splits `[profile.release]` (`lto = "off"`, `incremental = true`, `strip = "debuginfo"`) from `[profile.public]` (`lto = true`, `incremental = false`, `codegen-units = 1`, `strip = true`), matching how `rust/Cargo.toml` already builds `attnd`.

Shipped Linux and macOS releases keep the stripped fat-LTO binary by passing `ATTN_RUST_CLI_PROFILE=public` through `scripts/lib/rust-build-store.sh`, `release-preflight.yml`, `release-linux.yml`, `release-macos-app.yml`, and `scripts/linux-bundle.sh` (`attn_key` in `bundle.json`).

Measured on an Apple Silicon MacBook Air (`cargo build --locked` in a clean temp target dir, then touching `cli/protocol/src/lib.rs` to simulate a protocol change, plus a 50-run average of `attn --help`):

| Metric | `public` (prior default) | `release` (new local `make`) |
|---|---:|---:|
| Cold build | 168.37 s | 47.53 s |
| Protocol rebuild (`cli/protocol/src/lib.rs`) | 149.09 s | 7.58 s |
| Binary size | 3.20 MiB | 5.00 MiB |
| `attn --help` startup (50-run avg) | 5.69 ms | 5.67 ms |
