#!/usr/bin/env bash
set -euo pipefail

# land runs this on the rebased commits when main moved after the gate passed.
# LAND_CHECKED_BASE..LAND_BASE is what arrived since, LAND_BASE..HEAD the landing.
cd "$(git rev-parse --show-toplevel)"

rust_paths="$(awk '$1 == "group" && $2 == "rust" { print $3 }' scripts/landing-tests)"
changed="$(git diff --name-only "$LAND_CHECKED_BASE" "$LAND_BASE"; git diff --name-only "$LAND_BASE" HEAD)"
if ! grep -qE "$rust_paths" <<<"$changed"; then
  echo "land: neither this landing nor what arrived on main touches the Rust workspace"
  exit 0
fi
make check-rust
