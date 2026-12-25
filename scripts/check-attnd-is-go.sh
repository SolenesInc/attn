#!/usr/bin/env bash
# Fails unless each binary is the Go attnd, so that no app, package or release
# carries the Rust attnd, which runs only a part of attn (rust/attnd). With
# --or-built-for, the app of that one named instance also takes a Rust attnd
# that was built for it.
set -euo pipefail

readonly usage="usage: check-attnd-is-go.sh [--or-built-for INSTANCE] ATTND_BINARY..."
instance=""
if [ "${1:-}" = --or-built-for ]; then
  [ "$#" -ge 2 ] || { echo "$usage" >&2; exit 2; }
  instance="$2"
  shift 2
fi
[ "$instance" != default ] || instance=""
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }
readonly instance
readonly package=github.com/victorarias/attn/cmd/attnd

for binary in "$@"; do
  built="$(go version -m "$binary" 2>/dev/null | awk '$1 == "path" { print $2; exit }')" || true
  [ "$built" != "$package" ] || continue
  if [ -n "$instance" ] && [ "$("$binary" _built-for 2>/dev/null)" = "$instance" ]; then
    continue
  fi
  echo "error: $binary is not the Go attnd ($package), so it must not be packed. The Rust attnd in rust/ ships only when the daemon switches to Rust." >&2
  exit 1
done
