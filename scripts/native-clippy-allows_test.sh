#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-native-clippy-allows-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/native/crates/demo/src"
printf '#[allow(clippy::disallowed_methods)]\nfn ok() {}\n' >"$work/native/crates/demo/src/ok.rs"
printf '#![expect(clippy::disallowed_methods, reason = "listed")]\nfn ok_expect() {}\n' >"$work/native/crates/demo/src/ok_expect.rs"
printf 'native/crates/demo/src/ok.rs\treason\nnative/crates/demo/src/ok_expect.rs\treason\n' >"$work/native/clippy-allows.tsv"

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
grep -qF 'native/crates/demo/src/multiline.rs carries allow/expect(clippy::disallowed_methods)' "$work/out" || fail "missing multiline allow message"
rm "$work/native/crates/demo/src/multiline.rs"

cat >"$work/native/crates/demo/src/multiline_expect.rs" <<'RS'
#[expect(
    clippy::disallowed_methods,
    reason = "multiline expect must still be checked"
)]
fn sneak() {}
RS
if run; then fail "unlisted multiline expect was accepted"; fi
grep -qF 'native/crates/demo/src/multiline_expect.rs carries allow/expect(clippy::disallowed_methods)' "$work/out" || fail "missing multiline expect message"
rm "$work/native/crates/demo/src/multiline_expect.rs"

for attribute in \
  '#[expect(clippy::disallowed_methods, reason = "unlisted")]' \
  '#[cfg_attr(target_os = "macos", allow(clippy::disallowed_methods))]' \
  '#![cfg_attr(test, allow(clippy::disallowed_methods))]' \
  '#[cfg_attr(target_os = "macos", expect(clippy::disallowed_methods, reason = "unlisted"))]' \
  '#![cfg_attr(test, expect(clippy::disallowed_methods, reason = "unlisted"))]'; do
  printf '%s\nfn sneak() {}\n' "$attribute" >"$work/native/crates/demo/src/conditional.rs"
  if run; then fail "unlisted conditional allow/expect was accepted: $attribute"; fi
  grep -qF 'native/crates/demo/src/conditional.rs carries allow/expect(clippy::disallowed_methods)' "$work/out" || fail "missing conditional allow/expect message: $attribute"
  rm "$work/native/crates/demo/src/conditional.rs"
done

printf 'fn method_expect() { Some(1).expect("clippy::disallowed_methods"); }\n' >"$work/native/crates/demo/src/method_expect.rs"
run || fail "method .expect() was falsely treated as an attribute"
rm "$work/native/crates/demo/src/method_expect.rs"

printf 'fn ok() {}\n' >"$work/native/crates/demo/src/ok.rs"
if run; then fail "stale allowlist row was accepted"; fi
grep -qF 'no longer carries allow/expect(clippy::disallowed_methods)' "$work/out" || fail "missing stale allowlist message"

echo "native-clippy-allows_test: ok"
