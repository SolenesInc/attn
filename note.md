Trim 100 redundant, wording/help, and pre-`v0.15.0` legacy stack tests from `cmd/attnd/` (531 -> 431 total including `-tags realclaude`; 407 default) under the updated testing policy (`docs/internal/testing.md`):

- Delete 37 whole `cmd/attnd/*_stack_test.go` files (3 pre-`v0.15.0` legacy + 34 plain CLI CRUD/help/wording duplicates already covered at wire level). Relocate shared surviving helpers from 11 of those files into `cmd/attnd/helpers_stack_test.go` and remove 48 newly unused helpers (`staticcheck` `U1000`).
- Remove 48 plain CLI/wording/variant `Test*` functions across 24 mixed `cmd/attnd/*_stack_test.go` files (keeping all crash, restart, upgrade, outpost, and PTY-host durability coverage).
- Remove now-unused `internal/prompttest/` (`settings-help.json` and `settings-registry.json` had their sole caller in `TestSettingsCLIDiscoversReadsAndSavesDaemonSettings`).
- Update `scripts/landing-tests` (replace the two removed `cmd/attnd` entries in `group prompts` with fast `./internal/prompts` registration/render tests; drop the four removed entries from `group cli-help`), `scripts/verify-terminal-move.sh`, `scripts/verify-monitor-routing.sh`, `.agents/skills/promote-or-drop-experimental/SKILL.md`, and `.agents/skills/drive-attn/features/*.md`.

Verified:
- `make lint-go GO_PACKAGES=./cmd/attnd` clean (both default and `-tags realclaude` `staticcheck` clean).
- `./scripts/test-go.sh --packages -tags realclaude -run '^$' ./cmd/attnd` compiled cleanly.
- `bash scripts/land_test.sh` passed (`landing fast gate: OK`).
- `./scripts/check-agent-docs` passed.
