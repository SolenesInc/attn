#!/usr/bin/env bash
# Fails unless each binary is an attnd that carries the Notebook sync program.
# cargo builds an attnd without it and says nothing.
set -euo pipefail

[ "$#" -gt 0 ] || { echo "usage: check-attnd-carries-sync.sh ATTND_BINARY..." >&2; exit 2; }
readonly nothing=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855

for binary in "$@"; do
  carried="$(LC_ALL=C grep -aoE 'attn-notebook-sync sha256:[0-9a-f]{64}' "$binary" | head -1)" || true
  [ -z "$carried" ] || [ "$carried" = "attn-notebook-sync sha256:$nothing" ] || continue
  echo "error: $binary is no attnd with the Notebook sync program, so it must not be packed. Build it with make build." >&2
  exit 1
done
