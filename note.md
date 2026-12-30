Rewrite `.github/workflows/ci-macos.yml` to the 7 macOS jobs of D4 plus `Full macOS run`, switch macOS Daemon jobs and `make mac-check-daemon` to `scripts/test-go.sh` with `ATTN_GO_TEST_SERIAL_ATTN=1`, remove unused `build-app-acceptance` tar packing, restore `nightly.yml 20` in `scripts/check-limits`, and delete `rust.yml`, `native.yml`, `pty-upgrade.yml`, `attn-cli.yml`, `install-app-acceptance`, and `scripts/rust-target-tests*`.

### Checks run (measured)
- `actionlint` on `ci.yml`, `nightly.yml`, `ci-macos.yml`, `release.yml`, `restart-lost-macos-jobs.yml`, `native-clippy.yml`: pass
- `make test-scripts SCRIPT_TESTS="scripts/test-go_test.sh scripts/restart-lost-macos-jobs_test.sh scripts/land_test.sh scripts/refuse-full-list_test.sh scripts/ci-main-red_test.sh"`: all pass (including new FIFO `serial-attn` test in `test-go_test.sh`)
- `scripts/check-agent-docs`: pass
- `git grep` for all deleted files: zero matches

### Review
Reviewed by `CI does each check once · Orchestrator` (`f25c47a2-7f1a-4ce2-bb38-3d6fcedb7db8`); addressed all five findings (restored `nightly.yml 20` in `scripts/check-limits`, dropped `packages` from Mac Daemon (1) and rebalanced 18 shards 7/6/5, matched `mac-check-daemon` to Mac rules, removed unused tar packing from `build-app-acceptance`, removed `|| true` from `Clean instance before PTY upgrade`).
