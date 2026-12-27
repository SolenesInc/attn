#!/usr/bin/env bash
set -euo pipefail

# land runs this on the rebased commits when main moved after the gate passed.
# LAND_CHECKED_BASE..LAND_BASE is what arrived since, LAND_BASE..HEAD the landing.
cd "$(git rev-parse --show-toplevel)"

rust_paths="$(awk '$1 == "group" && $2 == "rust" { print $3 }' scripts/landing-tests)"
touches_rust() { grep -qE "$rust_paths" <<<"$(git diff --no-renames --name-only "$1" "$2")"; }
if ! touches_rust "$LAND_CHECKED_BASE" "$LAND_BASE" || ! touches_rust "$LAND_BASE" HEAD; then
  echo "land: this landing and what arrived on main do not both touch the Rust workspace, so it was checked as it is now"
  exit 0
fi
scripts/in-gate-clone clippy make check-rust
