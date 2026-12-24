# A cross-build without zig stops before cargo

`rust-build-store.sh provide <recipe> --target ...` without zig on the machine built with the host's linker and kept the result under the glibc 2.28 key, so a later build with zig got it back. It now stops with "cannot cross-build for x86_64-unknown-linux-gnu: no zig found" and never starts cargo.

- The new case in `scripts/rust-build-store_test.sh` failed on the old code ("the store built for glibc 2.28 without zig") and passes now.
- With zig and an empty store, `provide attn --target x86_64-unknown-linux-gnu` still builds, and `check-binary-glibc.sh` finds GLIBC_2.28.
- Not run on a Mac.
