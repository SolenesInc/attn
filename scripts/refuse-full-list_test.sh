#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
unset MAKEFLAGS SCRIPT_TESTS
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-refuse-full-list.XXXXXX")"
trap 'rm -rf "$work"' EXIT
output="$work/output"
mkdir -p "$work/no-tools" "$work/home"
for tool in go cargo rustup; do
  printf '#!/bin/sh\necho "%s started" >&2\nexit 1\n' "$tool" >"$work/no-tools/$tool"
  chmod +x "$work/no-tools/$tool"
done

in_an_agents_session() { env -u CI -u ATTN_LAND_STEPS ATTN_AGENT=claude "$@" >"$output" 2>&1; }
in_a_shell() { env -u CI -u ATTN_LAND_STEPS ATTN_AGENT=shell "$@" >"$output" 2>&1; }
on_ci() { env -u ATTN_LAND_STEPS CI=true ATTN_AGENT=claude "$@" >"$output" 2>&1; }
fail() { echo "$1" >&2; cat "$output" >&2; exit 1; }

# A list that is not refused stops at its first tool instead of running.
refused() {
  if in_an_agents_session env PATH="$work/no-tools:$PATH" HOME="$work/home" "$@"; then fail "an agent's session started $*"; fi
  grep -qF 'Run the tests that prove your change, by name:' "$output" || fail "an agent's session started $*"
}
for list in test test-v test-watch test-native test-native-wire test-scripts; do
  refused make "$list"
done
refused scripts/test-go.sh
refused scripts/test-go.sh --job daemon-1
refused scripts/test-go.sh --packages -race ./internal/daemon
refused scripts/test-go.sh --packages ./...
refused scripts/rust-target-tests.sh --part 1/2
refused scripts/landing-tests.sh rust
refused scripts/landing-tests.sh --rust-crates attnd --unit 'cargo .'

in_an_agents_session make test-scripts SCRIPT_TESTS= || fail "an agent's session refused named script tests"
in_a_shell scripts/refuse-full-list 'the list' 'one test' || fail "a person's shell refused a full list"
on_ci scripts/refuse-full-list 'the list' 'one test' || fail 'CI refused a full list'
