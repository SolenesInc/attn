#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-native-color-policy-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

app="$work/native/crates/attn-app/src"
ui="$work/native/crates/attn-ui/src"
mkdir -p "$app" "$ui"
printf 'fn s() { attn_ui::colors::scheme_for(None); }\n' >"$app/lib.rs"
printf 'fn k() { let _ = Color::BLACK; }\n' >"$ui/keycap.rs"
printf 'scheme_for\tnative/crates/attn-app/src/lib.rs\tcentral cache\ncolor_literal\tnative/crates/attn-ui/src/keycap.rs\toverlay\n' >"$work/native/color-policy-allows.tsv"

run() {
  NATIVE_COLOR_POLICY_ROOT="$work" bash "$root/scripts/native-color-policy" >"$work/out" 2>&1
}

fail() {
  echo "native-color-policy_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

run || fail "allowlisted baseline failed"

printf 'fn bad() { let _ = Color::WHITE; }\n' >"$app/bad.rs"
if run; then fail "unlisted Color::WHITE was accepted"; fi
grep -qF 'native/crates/attn-app/src/bad.rs uses Color::BLACK or Color::WHITE' "$work/out" || fail "missing Color::WHITE message"
rm "$app/bad.rs"

printf 'fn bad() { attn_ui::colors::scheme_for(None); }\n' >"$app/bad_scheme.rs"
if run; then fail "unlisted scheme_for was accepted"; fi
grep -qF 'native/crates/attn-app/src/bad_scheme.rs reads attn_ui::colors::scheme_for or SCHEMES' "$work/out" || fail "missing scheme_for message"
rm "$app/bad_scheme.rs"

printf 'fn bad() { let _ = attn_ui::colors::SCHEMES; }\n' >"$app/bad_schemes.rs"
if run; then fail "unlisted SCHEMES was accepted"; fi
grep -qF 'native/crates/attn-app/src/bad_schemes.rs reads attn_ui::colors::scheme_for or SCHEMES' "$work/out" || fail "missing SCHEMES message"
rm "$app/bad_schemes.rs"

printf 'fn k() {}\n' >"$ui/keycap.rs"
if run; then fail "stale allowlist row was accepted"; fi
grep -qF 'matches nothing' "$work/out" || fail "missing stale allowlist message"

echo "native-color-policy_test: ok"
