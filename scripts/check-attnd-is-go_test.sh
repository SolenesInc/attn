#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-check-attnd-is-go-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

fail() {
  echo "check-attnd-is-go_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

build() {
  local module="$1" package="$2" out="$3"
  mkdir -p "$work/$out-src/$package"
  printf 'module %s\n\ngo 1.22\n' "$module" >"$work/$out-src/go.mod"
  printf 'package main\n\nfunc main() {}\n' >"$work/$out-src/$package/main.go"
  (cd "$work/$out-src" && CGO_ENABLED=0 go build -buildvcs=false -o "$work/$out" "./$package")
}

build github.com/victorarias/attn cmd/attnd go-attnd
build github.com/victorarias/attn cmd/attn-other other
printf '#!/bin/sh\n' >"$work/script"
chmod +x "$work/script"

printf '#!/bin/sh\n[ "$1" = _built-for ] && echo rust\n' >"$work/for-rust"
chmod +x "$work/for-rust"

check() { bash "$root/scripts/check-attnd-is-go.sh" "$@" >"$work/out" 2>&1; }

check --or-built-for rust "$work/for-rust" "$work/go-attnd" || fail "the app of rust refused its attnd"
if check "$work/for-rust"; then fail "a release took an attnd built for an instance"; fi
for instance in "" default dev Rust; do
  if check --or-built-for "$instance" "$work/for-rust"; then fail "instance '$instance' took the attnd of rust"; fi
done

check "$work/go-attnd" || fail "the Go attnd was refused"
for binary in other script missing; do
  if check "$work/go-attnd" "$work/$binary"; then fail "$binary was accepted as the Go attnd"; fi
  grep -qF "$work/$binary is not the Go attnd" "$work/out" || fail "the refusal of $binary does not name it"
done
