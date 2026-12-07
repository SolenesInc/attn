Trim and consolidate 576 `Test*` functions in `internal/daemon/` (1,947 -> 1,371 source `Test*`, 1,370 on Linux) under the updated testing policy (`docs/internal/testing.md`, rolling `v0.15.0` migration floor):

- Delete 235 whole `internal/daemon/*_test.go` files (502 `Test*` + 7 dead 0-test helper files):
  - 7 pre-`v0.15.0` legacy migration/retirement files (15 `Test*`) plus dead `internal/daemon/testdata/retired-attn-skill`.
  - 17 white-box `package daemon` files (10 test files = 26 `Test*` + 7 dead helpers), keeping pure kernel/doc-contract tests and benchmarks.
  - 20 duplicate `agent_tools_*` parity/wording clones (52 `Test*`), keeping core tool/nav/codex/plugin coverage.
  - 95 cosmetic/copy/tooltip/wording/non-critical micro-feature wire files (256 `Test*`).
  - 28 rare pausepoint/micro-race files (59 `Test*`), keeping the 25 durability/crash/recovery pausepoint suites.
  - 68 small redundant sibling files (94 `Test*`).
  - Relocate shared surviving `package daemon_test` helpers from 52 removed files into `internal/daemon/shared_wire_helpers_test.go` (1,055 lines) and prune 292 newly unused helper declarations (`staticcheck` `U1000`).
- Remove 11 pre-`v0.15.0` legacy `Test*` functions across 9 surviving files (keeping post-`v0.15.0` tests in `worktree_sweep_outpost_wire_test.go` and `asks_wire_test.go`).
- Trim and fold 63 `Test*` across the 7 largest daemon wire files (24 pure drops + 39 folded into `t.Run` subtests preserving distinct behavioral cases), and remove two leftover `w.LogDaemonTail()` debug calls in `codex_hidden_wire_test.go`.
- Remove 20 now-stale entries from `scripts/testlint/main.go` (18 `allowedInternalDaemonTests` + 2 `allowedWaits`), prune deleted paths from `scripts/verify-monitor-routing.sh`, and update 32 `.agents/skills/drive-attn/features/*.md` files.

Verified:
- `make lint-go GO_PACKAGES=./internal/daemon` passed (0 warnings across `staticcheck`, `lifetimelint`, `daemonlint`, `remotepathlint`, `buslint`, `testlint`, `harnesslint`).
- `./scripts/check-agent-docs` passed.
- Ran all 26 folded/edited top-level tests (covering all 39 folded `t.Run` subtests): `ok github.com/victorarias/attn/internal/daemon 21.084s`.
