#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-cargo-feature-drift-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

# crate NAME [MANIFEST LINES] writes a package.
crate() {
  mkdir -p "$work/$1/src"
  touch "$work/$1/src/lib.rs"
  printf '[package]\nname = "%s"\nversion = "1.0.0"\nedition = "2024"\n%s\n' "${1##*/}" "${2:-}" >"$work/$1/Cargo.toml"
}

run() {
  (cd "$work/native" && cargo generate-lockfile --offline --quiet)
  CARGO_TERM_COLOR=always CARGO_FEATURE_DRIFT_ROOT="$work" "$root/scripts/cargo-feature-drift" native >"$work/out" 2>&1
}

fail() {
  echo "cargo-feature-drift_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

mkdir -p "$work/native"
cp "$root/rust-toolchain.toml" "$work/"
printf '[workspace]\nresolver = "3"\nmembers = ["attn-features", "plain", "extra"]\n[workspace.lints.rust]\n' >"$work/native/Cargo.toml"
crate leaf $'[workspace]\n[features]\nfast = []\nslow = []'
crate native/attn-features $'[lints.cargo]\nunused_dependencies = "allow"'
crate native/plain $'[lints]\nworkspace = true\n[dependencies]\nattn-features = { path = "../attn-features" }\nleaf = { path = "../../leaf" }'
crate native/extra $'[lints]\nworkspace = true\n[dependencies]\nleaf = { path = "../../leaf" }'
run || fail "members that ask for the same features were refused"

crate native/extra $'[lints]\nworkspace = true\n[dependencies]\nattn-features = { path = "../attn-features" }\n[dev-dependencies]\nleaf = { path = "../../leaf", features = ["fast"] }'
if run; then fail "a feature that only one member's tests ask for was accepted"; fi
grep -qF 'leaf v1.0.0 on x86_64-unknown-linux-gnu lacks fast in' "$work/out" || fail "the crate and the feature are not named"
grep -qF 'leaf v1.0.0 on aarch64-apple-darwin lacks fast in' "$work/out" || fail "the macOS target is not checked"
grep -qF '`cargo test -p plain`' "$work/out" || fail "the build is not named"
grep -qF "Cargo.toml of native/'s attn-features" "$work/out" || fail "the manifest to change is not named"

crate native/attn-features $'[lints.cargo]\nunused_dependencies = "allow"\n[dependencies]\nleaf = { path = "../../leaf", features = ["fast"] }'
run || fail "a feature named in attn-features was refused"

crate native/extra $'[lints]\nworkspace = true\n[dependencies]\nattn-features = { path = "../attn-features" }\n[target.\'cfg(target_os = "macos")\'.dependencies]\nleaf = { path = "../../leaf", features = ["slow"] }'
if run; then fail "a feature that only macOS asks for was accepted"; fi
if grep -qF 'on x86_64-unknown-linux-gnu' "$work/out"; then fail "a macOS feature was reported for Linux"; fi

crate native/extra $'[dependencies]\nattn-features = { path = "../attn-features" }'
if run; then fail "a member missing [lints] was accepted"; fi
grep -qF 'native/extra/Cargo.toml' "$work/out" || fail "missing [lints] did not name the manifest"
grep -qF 'workspace = true' "$work/out" || fail "missing [lints] did not say how to fix it"

crate native/extra $'[lints]\n[dependencies]\nattn-features = { path = "../attn-features" }'
if run; then fail "a member with empty [lints] was accepted"; fi
grep -qF 'native/extra/Cargo.toml' "$work/out" || fail "empty [lints] did not name the manifest"

crate native/extra $'[lints.clippy]\nall = "deny"\n[dependencies]\nattn-features = { path = "../attn-features" }'
if run; then fail "a member with local [lints.clippy] override was accepted"; fi
grep -qF 'native/extra/Cargo.toml' "$work/out" || fail "local [lints.clippy] override did not name the manifest"

echo "cargo-feature-drift_test: ok"
