#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-native-clippy-allows-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/native/crates/demo/src"
printf '#[allow(clippy::disallowed_methods)]\nfn ok() {}\n' >"$work/native/crates/demo/src/ok.rs"
printf 'native/crates/demo/src/ok.rs\treason\n' >"$work/native/clippy-allows.tsv"

run() {
  NATIVE_CLIPPY_ALLOWS_ROOT="$work" bash "$root/scripts/native-clippy-allows" >"$work/out" 2>&1
}

fail() {
  echo "native-clippy-allows_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

run || fail "clean baseline failed"

cat >"$work/native/crates/demo/src/multiline.rs" <<'RS'
#[allow(
    clippy::disallowed_methods,
    reason = "multiline allow must still be checked"
)]
fn sneak() {}
RS
if run; then fail "unlisted multiline allow was accepted"; fi
grep -qF 'native/crates/demo/src/multiline.rs carries allow(clippy::disallowed_methods)' "$work/out" || fail "missing multiline allow message"
rm "$work/native/crates/demo/src/multiline.rs"

printf 'fn ok() {}\n' >"$work/native/crates/demo/src/ok.rs"
if run; then fail "stale allowlist row was accepted"; fi
grep -qF 'no longer carries allow(clippy::disallowed_methods)' "$work/out" || fail "missing stale allowlist message"

echo "native-clippy-allows_test: ok"
