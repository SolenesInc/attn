#!/usr/bin/env bash
set -euo pipefail

# land runs this on the rebased commits when main moved after the gate passed.
# LAND_CHECKED_BASE..LAND_BASE is what arrived since, LAND_BASE..HEAD the landing.
cd "$(git rev-parse --show-toplevel)"
source scripts/lib/gate-steps.sh

started_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
ATTN_LAND_STEPS="$(mktemp "${TMPDIR:-/tmp}/attn-land-steps.XXXXXX")"
export ATTN_LAND_STEPS
write_record() { write_land_record recheck "$started_at" "$1" || echo "land: the record of this check was not written" >&2; }
finish_recheck() {
  write_record "$?"
  rm -f "$ATTN_LAND_STEPS"
}
trap finish_recheck EXIT
trap 'exit 130' INT TERM HUP
write_record running

if ! git diff --quiet "$LAND_CHECKED_BASE" HEAD -- scripts/harnesslint; then timed_step lint-harness make lint-harness; fi
source scripts/lib/check-rust-paths.sh
source scripts/lib/kiln.sh
arrived="$(git diff --no-renames --name-only "$LAND_CHECKED_BASE" "$LAND_BASE")"
landing="$(git diff --no-renames --name-only "$LAND_BASE" HEAD)"
if check_workspace_lints_reads_one <<<"$arrived" && check_workspace_lints_reads_one <<<"$landing"; then
  timed_step check-workspace-lints make check-workspace-lints
fi
if ! check_rust_reads_one <<<"$arrived" || ! check_rust_reads_one <<<"$landing"; then
  echo "land: this landing and what arrived on main do not both change what make check-rust reads, so it was checked as it is now"
  exit 0
fi
if kiln_is_configured; then
  kiln_enable_for_landing
fi
timed_step check-rust make check-rust
