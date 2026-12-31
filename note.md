Remove the Mac app build and four scenarios from `CI macOS` and remove `Release preflight` from `Nightly`, now that `Release nightly` published `v0.20.1-nightly.20261231` (run 52911019707) and ran all four Mac scenarios on the packaged app.

## What changed

- **`.github/workflows/ci-macos.yml`**:
  - Moved `TestModules*` into `Native` (`needs: daemon-build`, `if: "!cancelled()"` so native checks still run when `Daemon build` fails), building `attn-module-check` on top of `Native`'s already-compiled `attn-tile` and reusing `take-built-attnd`, `cache-attnd-linked`, and `cache-attn-cli` (debug).
  - Slimmed `app` ("App and PTY upgrade") into `pty-upgrade` ("PTY upgrade"), deleting the app build, four scenarios, display-mode step, Node/pnpm/neovim setup, evidence artifact upload, and the 1.9 GB `nightly-build-app-acceptance` artifact.
  - Updated `Full macOS run` dependencies to `[daemon-build, daemon, crates, native, pty-upgrade]`.
- **`.github/workflows/nightly.yml`** and **`.github/workflows/release-preflight.yml`**:
  - Removed the `release-preflight` job from `Nightly` and deleted `release-preflight.yml`.
- **`.github/actions/build-app-acceptance/action.yml`**:
  - Removed dead macOS branches; only Linux `ci.yml` uses this action now.
- **`Makefile`** and **`docs/internal/making-a-release.md`**:
  - Moved `MAC_CHECK_SCENARIOS` to an explicit list (`native-terminal-core native-browser native-browser-chromium`) instead of scraping `ci-macos.yml`, and updated the release doc to explain what `ci-macos.yml` vs `Release nightly` tests.
- **`.agents/skills/sheriff/SKILL.md`** and **`scripts/restart-lost-macos-jobs_test.sh`**:
  - Dropped the deleted `app-acceptance-macos-native-evidence-<attempt>` artifact reference and updated the fixture job name to `PTY upgrade`.

## Verification

- Validated YAML syntax of `ci-macos.yml`, `nightly.yml`, and `build-app-acceptance/action.yml` via `gopkg.in/yaml.v3`.
- Verified `MAC_CHECK_SCENARIOS=native-terminal-core native-browser native-browser-chromium`.
- Ran `scripts/restart-lost-macos-jobs_test.sh`, `scripts/ci-main-red_test.sh`, `scripts/release_test.sh`, and `scripts/release-green-runs_test.sh` (all passed).
- Reviewed by the Orchestrator of `s-0rz853` (`deletion-list.diff` on `s-9ve6rw`).
