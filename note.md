Apply the rolling `v0.15.0` migration test floor in `internal/store`, remove overlapping direct-store tests already guarded by daemon wire/stack tests, and route `OpenDBAtSchemaVersion` through the incremental `replayedImages` snapshot cache (`internal/store`: 102 → 42 tests, −60 tests; local wall time 26.88s → 11.89s, 12.94s with `-race`).

Deleted:
- 34 pre-`v0.15.0` (`2026-11-17`) frozen migration test files (40 tests) + `legacy_tasks_test.go` (3 tests) + `TestHomeSettingsUpgradePreservesPreviousDatabaseAndOutbox` in `settings_copy_test.go` (1 test, keeping SQL copy-trigger test) + unused `apps_retirement_test.go` helper file.
- 8 overlapping non-migration store test files (16 tests): `automations_test.go`, `profiles_test.go`, `profiles_session_end_test.go`, `session_ledger_test.go`, `conversation_claim_test.go`, `analytics_import_test.go`, `file_activity_test.go`, `home_move_test.go` (moved `mustCreateProfile` to `migration_fixture_test.go` and dropped 3 newly unused helpers).
- Cleaned references in `scripts/landing-tests` and `.agents/skills/drive-attn/features/{automations,ledger,queue-flow}.md`.

Verified:
- `./scripts/test-go.sh --packages -count=1 ./internal/store` (`11.890s`)
- `./scripts/test-go.sh --packages -race -count=1 ./internal/store` (`12.942s`)
- `make lint-go GO_PACKAGES=./internal/store`
- `make check-migrations`
- `make check-schema`
- `./scripts/check-agent-docs`
