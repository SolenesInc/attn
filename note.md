Removes the nightly SDK parity matrix job and command (`s-8bvayw`, step 1 of `s-2dyp9n`).

- Deleted the `sdk-parity` job in `.github/workflows/ci.yml`, its `acceptance.needs` entry, and `sdk-parity` from `./scripts/ci-acceptance.sh` and `scripts/ci-acceptance_test.sh`.
- Deleted `sdk-parity matrix` (`matrix.go`, `matrix_steps.go`, `matrix_steps_test.go`, `offline_linux.go`, `offline_other.go`) and moved the helpers `bump` and `floor` still call (`cliRuns`, `newCLIRuns`, `realCLIRecordings`) into `live.go` until step 2 (`s-8st71d`).
- Removed nightly matrix references from `.agents/skills/sheriff/SKILL.md`, `docs/internal/harnesses/claude.md`, and `docs/internal/sdk-parity.md`.

Verified: `make lint-go`, `go build ./scripts/sdk-parity`, `./scripts/ci-acceptance_test.sh`, and repo-wide search confirming no workflow, script, skill, or doc names the SDK parity matrix. Reviewed by `verify-docs`/`verify-tests` and an adversarial reader (no findings).
