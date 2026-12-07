Retire legacy prompt compatibility golden snapshots (9 files, 10 tests, ~534 KB JSON), Go-CLI stdlib parity tests/corpora (2 Rust test files, 7 tests, 10 JSONL/JSON files ~700 KB, trimmed `cmd/cligen/corpus.go`), and fold repeated single-example tests in 5 Go kernel packages into table-driven tests (−34 top-level `Test*` functions, zero assertions lost; total −51 tests).

Removed:
- 9 `*_prompt_compatibility_test.go` files (10 tests) + 10 golden JSON files under `internal/prompttest/testdata/` (kept `settings-help.json` and `settings-registry.json` for `cmd/attnd/settings_stack_test.go`), plus unused `claude.BuildArgsForPromptTest`.
- `cli/attn/tests/go_compat.rs` (6 tests), `cli/attn/tests/go_compat_time.rs` (1 test), and 10 Go-stdlib `cli/testdata/` fixtures (kept `instance.jsonl`, `step_slug.jsonl`, `check_id.jsonl`, regenerated via `make generate-types`).
- Updated `scripts/landing-tests`, `scripts/testlint/main.go`, `scripts/land-resolve.sh`, `scripts/verify-delegation-placement.sh`, `scripts/verify-terminal-move.sh`, `docs/internal/testing.md`, `docs/internal/prompt-authoring.md`, and `.agents/skills/drive-attn/features/{agent-guidance,crew}.md`.

Consolidated into table-driven suites:
- `internal/notebook/document_test.go` (7 → 2)
- `internal/transcript/parser_test.go` (9 → 5) and `slice_test.go` (12 → 2)
- `internal/prreadiness/readiness_test.go` (10 → 2)
- `internal/sessioncost/sessioncost_test.go` (16 → 13)
- `internal/automation/automation_test.go` (15 → 11)

Verified:
- `make generate-types` (only `cli/testdata/{check_id,step_slug}.jsonl` regenerated)
- `cargo test --manifest-path cli/Cargo.toml --locked` (23/23 passed)
- `make check-cli` (fmt + clippy)
- `./scripts/test-go.sh --packages -count=1 ./internal/notebook ./internal/transcript ./internal/automation ./internal/prreadiness ./internal/sessioncost ./cmd/cligen`
- `make check-prompts`, `make lint-go`, `./scripts/check-agent-docs`, `bash scripts/land_test.sh`
