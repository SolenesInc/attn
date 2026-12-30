# Delete unused CI workflows, health issue jobs, gate scenario runs, and unreferenced scripts

Slice 1 of plot `s-0rz853` ("attn's CI does each check once"), seed `s-667vkb`.

## What changed

- **Gate scenario soak removed:** deleted `.github/workflows/acceptance-soak.yml`, `scripts/land-linux.sh`, `app/scripts/real-app-harness/{landing-scenarios,plan-soak}.mjs`, the scenario step in `scripts/land-gate.sh`, and its cases in `scripts/land_test.sh`. Kept `scenarioCatalog.mjs`, `matrixDigest.mjs`, and `run-soak.mjs` (used by the matrix and `linux-runner.mjs`).
- **Slopradar removed:** deleted `.github/workflows/slopradar.yml`.
- **Health issue reporting removed:** deleted `.github/workflows/release-health.yml`, `scripts/ci-branch-health.sh`, `scripts/release-health.sh`, their tests (`scripts/ci-branch-health_test.sh`, `scripts/release-health_test.sh`), the `branch-health` jobs in `.github/workflows/ci.yml` and `.github/workflows/ci-macos.yml`, `ci.yml`'s unused `changes.outputs.full`, and `release.yml`'s unused `issues: write` permissions on `linux-tests` and `macos-tests`.
- **Unreferenced scripts removed:** deleted 13 scripts in `scripts/` confirmed to have no callers (`verify-crew-operating-model.mjs`, `verify-handoff.mjs`, `verify-ssh-outposts/`, `verify-monitor-routing.sh`, `verify-conversation-moves.sh`, `verify-terminal-move.sh`, `verify-socket-frames.sh`, `verify-outpost-ledger-resume.sh`, `verify-delegation-placement.sh`, `verify-plugin-run-input.sh`, `verify-plugin-author-sdk.sh`, `analytics-payload-shapes.py`, `measure-syncthing-startup.py`).
- **Docs and skills updated:** removed references to the deleted workflows, scripts, jobs, and landing runner in `docs/internal/linux-runner.md`, `docs/internal/making-a-release.md`, `app/scripts/real-app-harness/AGENTS.md`, `app/scripts/real-app-harness/linux-runner.mjs`, `.agents/skills/land-on-main/SKILL.md`, `.agents/skills/sheriff/SKILL.md`, and `.agents/skills/sheriff/corrected-classes.md`.

## Jobs removed

- Per push run on `main`: 1 job (`Report branch health` in `ci.yml`).
- Per nightly/dispatch run on `main`: 1 job in `ci.yml` (`Report branch health`) and 1 job in `ci-macos.yml` (`Report branch health`).
- Per landing touching scenarios: 1 `acceptance-soak.yml` run (`Plan soak`, `Build App acceptance tree`, and 1 `Soak <scenario>` job per changed scenario) or SSH landing-runner step.
- Per pull request: 1 job (`slopradar` in `slopradar.yml`).
- Per completed release workflow run: 1 job (`Report release health` in `release-health.yml`).

## Verification

- `scripts/check-agent-docs`: passed.
- `make test-scripts SCRIPT_TESTS="scripts/release_test.sh scripts/land_test.sh scripts/ci-acceptance_test.sh scripts/ci-pass-records_test.sh scripts/ci-main-red_test.sh"`: all 5 passed.
- `make check-harness`: 42/42 passed.
- `make lint-js`: 0 warnings, 0 errors.
- YAML parsed cleanly for `.github/workflows/{ci,ci-macos,release}.yml` (`actionlint` not installed on this host).
- Tracked-file search outside `CHANGELOG.md` for all deleted workflows, scripts, and jobs: 0 matches.

## Pre-landing review

- `verify-tests`: no findings.
- `verify-docs`: 1 confirmed finding in `.agents/skills/sheriff/SKILL.md` Step 0 (finished delegates from earlier Sheriff runs sit on harvested repair seeds with unconfirmed checks, not open seeds) — fixed.
- Adversarial reader: 1 confirmed P1 finding in `.github/workflows/release.yml` (unused `issues: write` permissions on `linux-tests` and `macos-tests`) — fixed.
