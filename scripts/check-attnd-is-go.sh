#!/usr/bin/env bash
# Fails unless each binary is the Go attnd, so that no app, package or release
# carries the Rust attnd, which runs only a part of attn (rust/attnd).
set -euo pipefail

readonly usage="usage: check-attnd-is-go.sh ATTND_BINARY..."
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }
readonly package=github.com/victorarias/attn/cmd/attnd

for binary in "$@"; do
  built="$(go version -m "$binary" 2>/dev/null | awk '$1 == "path" { print $2; exit }')" || true
  if [ "$built" != "$package" ]; then
    echo "error: $binary is not the Go attnd ($package), so it must not be packed. The Rust attnd in rust/ ships only when the daemon switches to Rust." >&2
    exit 1
  fi
done
