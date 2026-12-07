Optimize CI workflows and pass-record gating with zero lost coverage:
- Scope Linux push/PR `RUNE_PLATFORM=linux` wire tests in `native.yml` to the 38 platform-branching modules matching `\bmac\(\)|this_machine|KeyPlatform::Mac` (full wire suite still runs on `schedule`/`workflow_dispatch`, and `land` still checks every changed wire file via `scripts/native-wire-as-linux`).
- Move `TestTheNativeApp*` from `native.yml` into `app-acceptance-matrix.yml`'s Linux `build` job (reusing the already-built `attn-app`, `attn`, `attnd`, `attn-pty-host`) and drop duplicate `ghostty-vt` steps.
- Exclude non-native Go/app/cli/pty-host paths from `native` in `.github/ci-inputs.yml` (keeping `cli/protocol/**` and the 8 embedded/test-history `internal/**` dirs) so Go-only pushes stop triggering the 11.6m `Native` job.
- Add `script_tests` pass-record group in `.github/ci-inputs.yml` and gate `script-tests` in `ci.yml` on `changes`.
- Start ClickHouse only on the `packages` matrix group (`group: 1`) in `ci.yml` and run `internal/daemon/analytics_ship_wire_test.go` against it there.
- In `scripts/test-pty-upgrade.sh`, pass `-buildvcs=false` and on Linux CI skip the non-release tests already executed by the `Daemon` job (keeping all release-upgrade tests and the `fish` login-shell subtest).

Verified:
- `bash -n scripts/test-pty-upgrade.sh`
- `bash scripts/ci-pass-records_test.sh`
- `bash scripts/ci-acceptance_test.sh`
- `bash scripts/candidate-gate_test.sh`
- `bash scripts/land_test.sh`
- `scripts/ci-pass-records keys`
- Confirmed transitive Go deps for `scripts/test-history`, `cmd/release-train`, and `scripts/harnesslint`.
