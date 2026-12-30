# A push run with 8 jobs

Rewrites `.github/workflows/ci.yml` from 32 jobs (~106 machine minutes) to 8 jobs (~62 machine minutes):
- **Programs**: builds debug `attnd` once (`share-built-attnd`) and caches debug `attn` once (`cache-attn-cli`).
- **Daemon (1..4)** (`ATTN_GO_TEST_SHARDS=10`): runs all Go daemon tests (`packages`, `daemon-1..10`, `attn-1..6`), ClickHouse analytics ship tests, Chromium artifact guard, `attnsync`, Go driver tests, and `rust/attn-testworld`.
- **Rust crates**: runs `--workspace --exclude attn-testworld` in parallel with `Programs`.
- **App**: builds and installs the Linux app tree locally using `Programs`'s `attnd` and `attn`, then runs `TestTheNativeApp`, `TestModules`, and all Linux scenarios via `real-app:serial-matrix`.
- **Result**: requires all jobs to pass (`if: '!cancelled()'`).

Moves all leaving Linux checks as-is into `.github/workflows/nightly.yml` (schedule `47 2 * * *` and `workflow_dispatch`, comparing migrations, Home Gateway API, and prompt readers against a 2-day-earlier commit of `main`). Removes pass records (`.github/ci-inputs.yml`, `.github/actions/ci-pass-record`, `scripts/ci-pass-records*`, `scripts/ci-acceptance*`), `.github/workflows/app-acceptance-matrix.yml`, scenario shard planning in `app/scripts/real-app-harness/`, and the unused split-`attnd` app-tree path. Embeds the 24 `.rs`/glob OS paths directly in `scripts/native-host-reads`, removes pass records and `pull_request` trigger from `ci-macos.yml` (keeping `Full macOS run` for `restart-lost-macos-jobs.yml`), and adapts `scripts/ci-main-red.sh`, `scripts/check-limits`, docs, and the Sheriff skill.

## Checks
- `actionlint v1.7.7` on `ci.yml`, `nightly.yml`, `ci-macos.yml`, `pty-upgrade.yml`, `release.yml`: 0 errors (verified YAML anchor fails `actionlint` syntax-check, so kept two lists with comment)
- `MIGRATION_BASE`, `HOME_GATEWAY_COMPAT_BASE`, `PROMPT_READERS_BASE` against 2-day-earlier commit `f7fd33ab89`: all 3 passed
- `scripts/native-host-reads` (positive + negative), `scripts/ci-main-red_test.sh`, `scripts/restart-lost-macos-jobs_test.sh`, `scripts/check-agent-docs`, `scripts/check-cloud-relay-privacy`, `make check-js-tools`: all passed
- Pre-landing reviews: Orchestrator of `s-0rz853` (6 items, all applied) and adversarial `research` reader (cleaned up dead split-`attnd` path and 3 non-`.rs` entries in `scripts/native-host-reads`; noted pre-existing omitted `TestTheArtifactsBrowserPageHidesCommentOnceNobodyReceivesComments` in Chromium step out of scope)
