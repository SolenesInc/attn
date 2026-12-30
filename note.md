Merge Linux nightly checks in `.github/workflows/nightly.yml` into the 3 Linux jobs of D4 (`Checks`, `Native`, `PTY upgrade` with Claude SDK replay), switch `Daemon (4)` drivers in `.github/workflows/ci.yml` off `scripts/rust-target-tests.sh`, and avoid building `attnd` in `make test-rust-claude-sdk`.

### Checks run (measured)
- `actionlint` on `.github/workflows/ci.yml`, `.github/workflows/nightly.yml`, `.github/workflows/native-clippy.yml`: pass
- `make test-scripts SCRIPT_TESTS=scripts/ci-main-red_test.sh`: pass
- `make test-rust-claude-sdk`: pass
- `./scripts/test-go.sh --packages -count=1 -v -run '^TestABridgeCarriesEverythingBothWays$' ./internal/bridge`: PASS (ran both Go_home and Go_outpost against `bridge_driver`)
- `./scripts/test-go.sh --packages -count=1 -v -run '^TestLastKnownGoodIsTheMostRecentlyPassedBuild$' ./internal/ptybackend`: PASS

### Review
Reviewed by `CI does each check once · Orchestrator` (`f25c47a2-7f1a-4ce2-bb38-3d6fcedb7db8`); addressed all findings (removed `Result` from `nightly.yml`, kept checks running after an earlier failed check with `!cancelled() && steps.<setup>.outcome == 'success'`, switched `setup-native` default cache key to `all`, raised `nightly.yml` limit in `scripts/check-limits` to 40 min from run 52725424148).
