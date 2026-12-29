# Compile `attnd` for Apple Silicon Macs on Linux as a link kit

Step 2 of `s-7438vf` (seed `s-wn8nkb`).

## What changed

- **Linux link-kit compilation (`scripts/lib/rust-build-store.sh`, `scripts/rust-mac-cc.sh`, `scripts/rust-mac-cxx.sh`, `scripts/rust-link-kit.sh`)**: `provide rust-attnd --target aarch64-apple-darwin` on Linux cross-compiles `attnd` with Zig's macOS headers (`SDKROOT` pointing to an empty directory, zero Apple SDK files) and captures linker arguments and inputs into `attnd.link-kit.tar.gz` under the exact key the Mac computes for its own release `provide rust-attnd`.
- **Mac link-time `attn-notebook-sync` (`rust/attnd/documents/src/sync_program.rs`, `rust/attnd/documents/build.rs`, `rust/attnd/build.rs`)**: on macOS, `attnd` reads `attn-notebook-sync` from Mach-O section `__DATA,__attn_sync` (gzip-compressed, prefixed with `attn-notebook-sync sha256:<64hex>` so `scripts/check-attnd-carries-sync.sh` stays unchanged). The Mac compiles and caches this section under `$store/attn-notebook-sync/<key>/section` from its own Go inputs, and links fetched link kits locally with `cc`. Missing or damaged kits fall back to a full local compile.
- **`buildahead` & docs (`blood/buildahead/steps.blood`, `blood/buildahead/README.md`, `docs/guide/tutorials/getting-started.md`, `rust/attn-asks/testdata/values.json`)**: `buildahead` passes `--target` to `ensure-toolchain`, and `getting-started.md` documents `buildahead` and Linux link kits.

## Verification

- **C9 (measured on `lynx` -> Mac, commit `481e5cf7a7`)**: key parity confirmed (`ca20e2fc...`); `provide rust-attnd` from `lynx` ran zero `rustc` invocations and finished in **47 s** (cold sync cache) and **33 s** (warm sync cache), under the 60 s target. Missing kit fell back and compiled in 189 s; damaged kit fell back and compiled in 25 s (warm target).
- **C10 (measured on Mac, commit `481e5cf7a7`)**: linked `attnd` passed `check-attnd-carries-sync.sh`, matched Mac-compiled `attnd` from the same commit in architecture (`Mach-O 64-bit executable arm64`), `minos 11.0` / `sdk 26.2`, and `otool -L` linked system libraries (identical diff). In named instance `c10kit`, the stamped linked daemon started, ran a mock Claude session, appended to the Notebook journal, and survived `daemon stop` + `daemon ensure` with the session intact; `TestNotebookSyncKeepsBothMachinesFilesAndMovesAsideAnUnknownOutpost` passed in 12.43 s against the exact stamped linked `./attnd`.
- **Review**: ran `verify-docs`, `verify-tests`, and an adversarial reviewer; fixed a P1 Linux `clippy -D warnings` dead-code error (`SHA256_HEX_LEN`), a Bash `set -u` bug in `link_from_kit`'s `FILELIST/*` handler caught by the strengthened end-to-end `-filelist` test, 2 docs clarity findings, and 5 test-strength findings.
