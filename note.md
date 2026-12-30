Skip release test suites when the parent commit already passed CI (`s-gfmbjm`).

- Added `scripts/release-green-runs.sh` so both `scripts/release.sh` and `.github/workflows/release.yml` (`Prepare`) answer the same question: whether a release commit with one parent changing only `CHANGELOG.md`, `VERSION`, and `changelog.d` has a green `ci.yml` push run or a green `ci-macos.yml` (`schedule` or `workflow_dispatch`) run.
- `Prepare` prints reused run links in its job summary and fails on GitHub API errors before creating a draft release. `linux-tests` and `macos-tests` skip when the parent is green (starting zero Blacksmith or GitHub test machines). `ready` ("Everything but the Mac tests") and `Publish` accept a skipped test job only when `Prepare` recorded a green parent run (or `--mac local` / `--mac skip` for macOS).
- `scripts/release.sh` prints the green CI status and run links before asking (and in `--dry-run`). `--mac local` keeps its meaning (runs `make mac-checks` locally and publishes from that Mac).
- Updated `docs/internal/making-a-release.md`, `scripts/release_test.sh`, and added `scripts/release-green-runs_test.sh`.
