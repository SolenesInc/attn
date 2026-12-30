# Shared bash 3.2 build UI and unified rust-build-store output

Implements seed `s-5j3cgd` (Child 1 of plot `s-2qsfcs`).

## Changes

- Added `scripts/lib/build-ui.sh` (pure bash 3.2, zero `tput` forks, works with or without `set -u`): `ui_color_enabled`, `ui_section`, `ui_row`, `ui_live`, `ui_live_end`, `ui_live_clear`, `ui_quiet`, `ui_quiet_in`, and `ui_codesign` using the 6-role ANSI 16-color SGR palette and 18-column layout from `s-2qsfcs`.
- Migrated `scripts/lib/rust-build-store.sh` onto `build-ui.sh` (`UI_FD=2`), extracted `kiln_parse_route_line` (single hook for `s-74g4cn`), deduplicated matched kiln routing lines while streaming warnings, errors, Cargo progress, version notices, and fallback reasons verbatim with ANSI color preserved, preserved exit codes `101` and `130`, added live TTY status and local build rows, and emitted dim `cached` rows under `ATTN_MAKE_UI=1` on local store hits.
- Added `scripts/build-ui_test.sh`, extended `scripts/rust-build-store_test.sh`, and updated fixture copy lists in `scripts/install-keeps-programs_test.sh`, `scripts/land_test.sh`, and `scripts/native-worktree-cache_test.sh`.

## Before and after

```text
Before:
        Kept result of the same build on lynx
rust-build-store: rust-attnd for aarch64-apple-darwin was ready on kiln (lynx) in 15 s

After:
  attnd              kiln cache (lynx) · 15s
  attn               cached          # when ATTN_MAKE_UI=1
```

## Verification

Passed on `a59dc137cb`:
- `bash scripts/build-ui_test.sh` and `/bin/bash scripts/build-ui_test.sh`
- `bash scripts/rust-build-store_test.sh` and `/bin/bash scripts/rust-build-store_test.sh`
- `bash scripts/install-keeps-programs_test.sh`
- `bash scripts/native-worktree-cache_test.sh`
- `bash scripts/land_test.sh`

## Review

- `verify-tests`: tightened `ui_live_end` line-separation check in `scripts/build-ui_test.sh`; removed internal-helper `kiln_parse_route_line` block from `scripts/rust-build-store_test.sh` (covered via CLI `provide` boundary).
- Adversarial reader: added `cd "$kiln_cwd" && exec env ...` in `scripts/lib/rust-build-store.sh` so SIGINT/SIGTERM kills `kiln` directly under stock macOS `/bin/bash` 3.2 instead of leaving it orphaned.
