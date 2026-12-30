#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-check-attnd-crates.XXXXXX")"
trap 'rm -rf "$work"' EXIT

crate() {
  mkdir -p "$1/src"
  touch "$1/src/lib.rs"
  printf '[package]\nname = "%s"\nversion = "1.0.0"\nedition = "2024"\n' "$2" >"$1/Cargo.toml"
}

check() { "$root/scripts/check-attnd-crates" >"$work/out" 2>&1; }
fail() {
  echo "check-attnd-crates_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

git init -q "$work"
cp "$root/rust-toolchain.toml" "$work/"
mkdir "$work/rust"
cd "$work/rust"
crate attnd/asks attnd-asks
crate attnd/agents attnd-agents
crate attnd/base attnd-base
crate attn-chats attn-chats
cat >Cargo.toml <<'EOF'
[workspace]
resolver = "3"
members = ["attnd/*", "attn-chats"]

[workspace.dependencies]
answers = { package = "attnd-asks", path = "attnd/asks" }
EOF
cat >>attnd/agents/Cargo.toml <<'EOF'
[dependencies]
shared = { package = "attnd-base", path = "../base" }
# See attnd-sessions.
EOF
cargo generate-lockfile --offline --quiet
check || fail "a mention of another feature in a comment was refused"

cat >>attnd/agents/Cargo.toml <<'EOF'
[target.'cfg(target_os = "linux")'.dependencies]
answers = { workspace = true, optional = true }
EOF
cat >>attnd/base/Cargo.toml <<'EOF'
[dependencies]
histories = { package = "attn-chats", path = "../../attn-chats" }
EOF
cargo generate-lockfile --offline --quiet
if check; then fail "forbidden dependencies under other names were accepted"; fi
grep -qF 'rust/attnd/agents declares attnd-asks' "$work/out" || fail "an inherited feature dependency was missed"
grep -qF 'rust/attnd/base declares attn-chats' "$work/out" || fail "a renamed attn-chats was missed"

echo "check-attnd-crates_test: ok"
