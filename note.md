Retires the local landing-gate clone/lock stack and `buildahead` now that `kiln` handles shared Rust builds and caching, while keeping clean plain-`cargo` local fallback (`KILN=local` or without `kiln` configured).

### What changed
- Deleted `scripts/lib/gate-clone.sh`, `scripts/lib/machine-clone.sh`, `scripts/in-gate-clone`, `scripts/in-gate-clone_test.sh`, `scripts/lib/rust-build-turn.sh`, `scripts/build-main-attnd`, `scripts/build-main-attnd_test.sh`, `.githooks/post-checkout`, `scripts/rust-mac-cc.sh`, `scripts/rust-mac-cxx.sh`, `scripts/rust-link-kit.sh`, and `blood/buildahead/`.
- Simplified `scripts/lib/rust-build-store.sh` to remove `ATTN_BUILD_STORE`, link-kit capture/linking, shared `attnd-build-*` folder syncing, and turn locks while keeping `kiln_try_provide`, local `cargo_build` fallback, local store eviction, Zig Linux cross-compile fallback, `build_notebook_sync`, and all subcommands (`provide`, `provide-in-worktree`, `provide-variants`, `key`, `entry`, `ensure-toolchain`, `build-env`).
- Simplified `scripts/land-gate.sh`, `scripts/land-recheck.sh`, `scripts/landing-tests.sh`, `scripts/lib/gate-steps.sh`, `scripts/lib/machine-cargo.sh`, and `scripts/nightly-build` to run directly in the worktree with `kiln_enable_for_landing` when configured and plain local `cargo` otherwise.
- Updated `scripts/rust-build-store_test.sh`, `scripts/land_test.sh`, `scripts/install-keeps-programs_test.sh`, `docs/internal/testing.md`, `docs/guide/tutorials/getting-started.md`, and `rust/attn-asks/testdata/values.json`.

### Verification
- `bash scripts/rust-build-store_test.sh` — passed
- `bash scripts/land_test.sh` — passed
- `bash scripts/install-keeps-programs_test.sh` — passed
- `make check-blood` — passed (36/36 tests, 0 lint findings)
- `cd rust && cargo test --locked -p attn-asks --test texts reading` — passed
- `scripts/check-agent-docs` — passed
- `git grep` audit — no stale references to deleted scripts or variables remain
