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
run() { TMPDIR="$work" RUNE_UPSTREAM="$work/upstream.git" RUNE_FORK="$work/fork.git" RUNE_CLONE="$work/clone" \
  "$root/scripts/rune-upstream" "$@" >"$work/out" 2>&1; }

# Upstream has two source files. The fork's main changes the first line of one.
up="$work/upstream-src"
git init -q -b dev "$up"
mkdir -p "$up/src" "$up/changelog/unreleased"
seq 1 10 >"$up/src/lib.rs"
echo text >"$up/src/text.rs"
touch "$up/changelog/unreleased/.keep"
base="$(commit "$up" "Rune")"
git clone -q --bare "$up" "$work/upstream.git"
git clone -q --bare "$up" "$work/fork.git"

fork="$work/fork-src"
git clone -q -b dev "$work/fork.git" "$fork"
git -C "$fork" checkout -q -b main
sed -i.bak '1s/.*/one, ours/' "$fork/src/lib.rs" && rm "$fork/src/lib.rs.bak"
echo "# The fork" >"$fork/FORK.md"
commit "$fork" "Fork" >/dev/null
git -C "$fork" push -q origin main
git clone -q "$work/fork.git" "$work/clone"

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

run digest || fail "digest failed"
expected="Upstream's dev is at $(described "$caret"): 5 commits and 2 changelog entries after $(described "$base"), its merge base with the fork's main.

## Text and IME (2)

$(line "$shape")
    - Shapes words.

$(line "$caret")
    touches src/lib.rs

## Linux and Wayland (1)

$(line "$wayland")

## Files the fork changed (1)

$(line "$last")
    touches src/lib.rs
    - Keeps the last line.
      It wraps.

## Elsewhere (1)

$(line "$fold")"
[ "$(cat "$work/out")" = "$expected" ] || fail "digest printed something else; expected:
$expected"

# The fork's own FORK.md is not an upstream file, so its delta is lib.rs alone.
# Only upstream's caret fix changes the line the fork changed.
run scorecard || fail "scorecard failed"
expected="upstream          $(described "$caret")
fork main         $(git -C "$fork" log -1 --format='%h (%as)' --abbrev=8 main)
merge base        $(described "$base")
commits           5
conflicted files  1
fork delta        1 upstream files, +1 -1 lines"
[ "$(cat "$work/out")" = "$expected" ] || fail "scorecard printed something else; expected:
$expected"
run scorecard "$wayland" || fail "scorecard for an upstream commit failed"
grep -qxF "upstream          $(described "$wayland")" "$work/out" &&
  grep -qxF "commits           3" "$work/out" &&
  grep -qxF "conflicted files  0" "$work/out" ||
  fail "scorecard did not stop at the upstream commit it was given"

# A sync merges upstream through the Wayland fix into the fork's main, which
# moves the merge base: the next digest starts after it.
git -C "$fork" fetch -q "$work/upstream.git" dev
git -C "$fork" merge -q --no-edit -X ours "$wayland" >/dev/null
git -C "$fork" push -q origin main
run digest || fail "digest after a sync failed"
head -1 "$work/out" | grep -qF ": 2 commits and 0 changelog entries after $(described "$wayland")," ||
  fail "digest did not start after the merge base the sync made"
grep -qF "$(line "$shape")" "$work/out" && fail "digest listed a commit the sync took"

echo "rune-upstream tests passed"
