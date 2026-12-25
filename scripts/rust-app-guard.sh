#!/usr/bin/env bash
# Shows that a Rust attnd built for one instance (make rust-app) can never be
# built for, packed for or started as production. Builds attnd, so CI runs it
# rather than make test-scripts.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-app-guard.XXXXXX")"
trap 'rm -rf "$work"' EXIT
export ATTN_PTY_HOST_SNAPSHOT_FORMAT="${ATTN_PTY_HOST_SNAPSHOT_FORMAT:-$(bash scripts/snapshot-format.sh)}"

fail() {
  echo "rust-app-guard: $1" >&2
  cat "$work/out" >&2
  exit 1
}

in_rust() { (cd rust && env -u RUSTUP_TOOLCHAIN ATTND_BUILT_FOR_INSTANCE="$1" ATTN_CHANNEL=source cargo "${@:2}" --locked) >"$work/out" 2>&1; }

for production in "" default; do
  if in_rust "$production" check -p attnd; then fail "attnd was built for '$production'"; fi
  grep -qF "must name an instance other than production" "$work/out" || fail "the build for '$production' failed for another reason"
done

in_rust rust test -p attnd --test isolation || fail "a build for rust does not keep to its instance"

in_rust rust build -p attnd || fail "attnd does not build for rust"
attnd="${CARGO_TARGET_DIR:-$root/rust/target}/debug/attnd"

for production in "" default; do
  if INSTANCE="$production" ATTN_BIN=/usr/bin/false ATTND_BIN="$attnd" ATTN_PTY_HOST_BIN=/usr/bin/false \
    VERSION=0 GIT_COMMIT=0 BUILD_TIME=0 bash scripts/build-app-instance.sh >"$work/out" 2>&1; then
    fail "an app of production was built with the Rust attnd"
  fi
  grep -qF "is not the Go attnd" "$work/out" || fail "the app of production was not refused for its attnd"
done
bash scripts/check-attnd-is-go.sh --or-built-for rust "$attnd" >"$work/out" 2>&1 || fail "the app of rust refused its attnd"
echo "rust-app-guard: ok"
