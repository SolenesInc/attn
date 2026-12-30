# Replace blood/rustlints with tomllib workspace-lint checks

Unit 1 (`s-18ywxw`) of plot `s-183t73`: replaces `blood/rustlints` and `check-workspace-lints` with compact Python `tomllib` workspace-lint checks inside `scripts/cargo-feature-drift` (for `rust/` and `native/`, exempting only `attn-features`) and `make check-cli` (for `cli/`, run in `nightly.yml`'s existing CLI step, not `ci-macos.yml`). Deletes `blood/rustlints/`, its unused `toml` entry in `package.lock`, and all `check-workspace-lints` wiring.

## Checks (commit `ff4b13740d`)
- `scripts/cargo-feature-drift_test.sh`: passed (updated passing fixtures + negative cases for missing `[lints]`, empty `[lints]`, and local `[lints.clippy]`).
- `scripts/cargo-feature-drift rust` (42.98s), `scripts/cargo-feature-drift native` (13.24s), `make check-cli` (0.95s), and `actionlint .github/workflows/nightly.yml`: all passed.
  - Added check latency (`n=10`, uncontended): `rust` median +0.010s (spread 0.002s), `native` median +0.002s (spread 0.001s), `make check-cli` median +0.341s (spread 0.310s).
- `scripts/land_test.sh`, `scripts/check-agent-docs`, and `make check-blood` (36/36 tests, 0 lint findings): all passed.
- `rg -n 'rustlints|check-workspace-lints'`: 0 matches.

## Review
- Independent review by the Orchestrator (`771501bf-c895-4561-985b-f82b98ea9cc8`): no findings; confirmed C2, C3, and C4; approved to land.
- `verify-docs` and `verify-tests`: no findings.
