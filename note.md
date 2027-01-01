Move Linux nightly jobs (`Checks`, `Native`, `PTY upgrade`) off GitHub Actions' 10 GB `rust-cache` onto `scripts/nightly-build` artifacts, matching `ci-macos.yml`.

- Why: On 1 January (`nightly.yml` run `53124507216`), all three nightly Linux jobs started cold despite `52943172013` saving their caches 24 hours earlier, because push runs churn the 10 GB Actions cache cap within ~4 hours. That left `Native` at 26.52 min (`11m 56s` compiling `test` profile + `3m 23s` clippy) against the 20-minute limit in `scripts/check-limits`, and evicted ~2.3 GB/night from push caches.
- What changed:
  - `.github/actions/setup-native/action.yml` and `.github/actions/setup-rust-daemon/action.yml`: added `rust-cache` input (default `'true'`) so `native-clippy` and push-run callers keep their Actions Rust cache unchanged while nightly Linux jobs pass `rust-cache: 'false'`.
  - `.github/workflows/nightly.yml`: added `take-nightly-build` after checkout and `keep-nightly-build` (`if: "!cancelled()"`) at the end of `Checks`, `Native`, and `PTY upgrade`, and removed `Swatinem/rust-cache` and its dead crate-pruning steps.
- Verification:
  - Verified `scripts/nightly-build` `cargo_target_folders` covers all 5 compiled workspaces (`cli`, `native`, `pty-host` incl. `test-variants/*`, `rust`, `rust/attnd-linked`).
  - Tested `scripts/nightly-build pack` and GNU `tar` 1.35 extraction (`zstd -dc | tar -xf - -C <tmp>`) in a temporary Linux repo: third-party crates, `-sys` sources, and `GOCACHE` packed and restored while repository crates were excluded.
  - Parsed all edited YAML files (`Bun.YAML.parse`); passed `scripts/ci-main-red_test.sh`, `scripts/check-release-workflows_test.sh`, and `scripts/workflow-eval_test.sh`.
  - Reviewed in full by Orchestrator (`f25c47a2`, `s-0rz853`), no findings.
