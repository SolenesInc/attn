#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rune-upstream-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

fail() { echo "rune-upstream: $*" >&2; cat "$work/out" >&2; exit 1; }
commit() { git -C "$1" add -A && git -C "$1" commit -qm "$2" && git -C "$1" rev-parse HEAD; }
line() { git -C "$up" log -1 --format='%h %as %s' --abbrev=8 "$1"; }
described() { git -C "$up" log -1 --format='%h (%as)' --abbrev=8 "$1"; }
run() { (cd "$work/attn" && TMPDIR="$work" RUNE_UPSTREAM="$work/upstream.git" RUNE_COPY="$work/copy.git" RUNE_CLONE="$work/clone" \
  "$root/scripts/rune-upstream" "$@") >"$work/out" 2>&1; }
pin() { printf 'rune = { git = "https://example.com/rune", rev = "%s" }\nrune-kit = { git = "https://example.com/rune", rev = "%s" }\n' "$1" "${2:-$1}" >"$work/attn/native/Cargo.toml"; }

git init -q "$work/attn"
mkdir -p "$work/attn/native"

up="$work/upstream-src"
git init -q -b dev "$up"
mkdir -p "$up/src" "$up/changelog/unreleased"
seq 1 10 >"$up/src/lib.rs"
echo text >"$up/src/text.rs"
touch "$up/changelog/unreleased/.keep"
base="$(commit "$up" "Rune")"
git clone -q --bare "$up" "$work/upstream.git"
git clone -q --bare "$up" "$work/copy.git"
git clone -q "$work/copy.git" "$work/clone"

# Upstream adds two changelog entries, then folds them into CHANGELOG.md.
echo "shaped" >"$up/src/text.rs"
echo "- Shapes words." >"$up/changelog/unreleased/shape.md"
shape="$(commit "$up" "feat(text): shape words")"
sed -i.bak '10s/.*/ten, upstream/' "$up/src/lib.rs" && rm "$up/src/lib.rs.bak"
printf -- '- Keeps the last line.\n  It wraps.\n' >"$up/changelog/unreleased/last-line.md"
last="$(commit "$up" "fix(core): keep the last line")"
echo wayland >"$up/src/wayland.rs"
wayland="$(commit "$up" "fix(wayland): reconnect")"
cat "$up"/changelog/unreleased/*.md >"$up/CHANGELOG.md"
rm "$up"/changelog/unreleased/*.md
fold="$(commit "$up" "docs: fold changelog fragments")"
sed -i.bak '1s/.*/one, upstream/' "$up/src/lib.rs" && rm "$up/src/lib.rs.bak"
caret="$(commit "$up" "fix(text): caret on the first line")"
git -C "$up" push -q "$work/upstream.git" dev

pin "$base"
run || fail "failed"
expected="Upstream's dev is at $(described "$caret"): 5 commits and 2 changelog entries after $(described "$base"), which attn pins.

## Text and IME (2)

$(line "$shape")
    - Shapes words.

$(line "$caret")

## Linux and Wayland (1)

$(line "$wayland")

## Elsewhere (2)

$(line "$last")
    - Keeps the last line.
      It wraps.

$(line "$fold")"
[ "$(cat "$work/out")" = "$expected" ] || fail "printed something else; expected:
$expected"

# attn pins a branch of its copy: one fix on top of upstream's Wayland fix.
patch="$work/patch-src"
git clone -q "$work/upstream.git" "$patch"
git -C "$patch" checkout -q -b patch-caret "$wayland"
echo "ours" >"$patch/src/caret.rs"
fix="$(commit "$patch" "Keep the caret")"
git -C "$patch" push -q "$work/copy.git" patch-caret
pin "$fix"
run || fail "failed with a patched pin"
head -1 "$work/out" | grep -qF ": 2 commits and 0 changelog entries after $(described "$wayland")," ||
  fail "did not start after the upstream commit under the patch"
grep -qF "$(line "$shape")" "$work/out" && fail "listed a commit the pin holds"

pin "$base" "$fix"
run && fail "read a manifest that pins two commits"
grep -qF "must pin exactly one Rune commit" "$work/out" || fail "did not say the manifest pins two commits"

echo "rune-upstream tests passed"
