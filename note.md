# A landing compiles the daemon once

The daemon's crate, `attnd`, was compiled twice in every landing that changed it: once as the program, and once more for its 53 unit tests. Now it holds none.

- 51 tests moved, with the code that they check, to the crates below it in the last five landings.
- The last two check the daemon's own table of features: that every command, step and checked setting has a feature, and that recorded machine commands read back the same. They now live in `rust/attnd/tests/features.rs` and ask the built program, through `attnd registered-features`. Only a debug build has that command. It reads and prints, and changes nothing.
- `test = false` in `rust/attnd/Cargo.toml` stops the second compile. Cargo would then skip a new test in `rust/attnd/src` without a word, so `scripts/check-attnd-unit-tests`, which `make check-rust` runs, refuses one and says where it belongs.
