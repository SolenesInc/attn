#!/usr/bin/env bash
set -euo pipefail

# land runs this on the rebased commits when main moved after the gate passed.
# LAND_CHECKED_BASE..LAND_BASE is what arrived since, LAND_BASE..HEAD the landing.
cd "$(git rev-parse --show-toplevel)"

if ! git diff --quiet "$LAND_CHECKED_BASE" HEAD -- scripts/harnesslint; then make lint-harness; fi
source scripts/lib/check-rust-paths.sh
changes_what_check_rust_reads() { git diff --no-renames --name-only "$1" "$2" | check_rust_reads_one; }
if ! changes_what_check_rust_reads "$LAND_CHECKED_BASE" "$LAND_BASE" || ! changes_what_check_rust_reads "$LAND_BASE" HEAD; then
  echo "land: this landing and what arrived on main do not both change what make check-rust reads, so it was checked as it is now"
  exit 0
fi
scripts/in-gate-clone clippy make check-rust
