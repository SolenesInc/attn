#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ "$(uname -s)" = Linux ] || { echo 'keep-main-attnd: gates start it on Linux only'; exit 0; }
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-keep-main-attnd-test.XXXXXX")" && pwd -P)"
keeper=""
trap end_the_keeper EXIT
export XDG_CACHE_HOME="$work/cache" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
clone="$XDG_CACHE_HOME/attn/main-clone"
end_the_keeper() {
  rm -f "$clone.wanted"
  [ -z "$keeper" ] || { look_again; wait "$keeper"; }
  rm -rf "$work"
}
fail() { echo "$1" >&2; [ ! -f "$clone.log" ] || cat "$clone.log" >&2; exit 1; }

mkfifo "$work/built" "$work/looks"
exec 7<>"$work/built" 8<>"$work/looks"
mkdir "$work/bin"
printf '#!/bin/sh\nread -r _ <%s\n' "$work/looks" >"$work/bin/sleep"
chmod +x "$work/bin/sleep"
export PATH="$work/bin:$PATH" BUILT="$work/built"
look_again() { echo >&8; }
next_build() { read -r build <&7; }

git init -q --bare -b main "$work/origin"
git clone -q "$work/origin" "$work/landing" 2>/dev/null
cd "$work/landing"
git config user.name test
git config user.email test@example.invalid
mkdir -p scripts/lib rust
cp "$root/scripts/keep-main-attnd" scripts/
cp "$root/scripts/lib/"{libghostty-vt,lock-fd,machine-clone,sha256}.sh scripts/lib/
cat >scripts/lib/rust-build-store.sh <<'EOF'
echo "$* $(cat rust/version) in place:$ATTN_RUST_ATTND_IN_PLACE $ATTN_RUST_ATTND_PROFILE nice:$(nice)" >"$BUILT"
[ "$(cat rust/version)" != broken ]
EOF
land() {
  echo "$1" >rust/version
  git add .
  git commit -qm "$1"
  git push -q origin HEAD:main
}
land one

(scripts/keep-main-attnd; echo "the keeper ended with $?" >"$BUILT") &
keeper=$!
next_build
[ "$build" = 'provide rust-attnd one in place:1 debug nice:19' ] || fail "the first main was built as: $build"

scripts/keep-main-attnd || fail 'a second one did not leave the work to the first'
echo unpushed >rust/version
look_again
land broken
look_again
next_build
[[ "$build" == *' broken '* ]] || fail "what was built is not the new main: $build"
land two
land three
look_again
next_build
[[ "$build" == *' three '* ]] || fail "after a main that does not compile the newest was not built next: $build"

printf '\necho "newer keeper" >"$BUILT"\n' >>scripts/keep-main-attnd
sed -i 's/^idle_minutes=.*/idle_minutes=0/' scripts/keep-main-attnd
land four
look_again
next_build
[ "$build" = 'newer keeper' ] || fail "the keeper did not become the one of the new main: $build"
next_build
[ "$build" = 'the keeper ended with 0' ] || fail "the keeper did not end when no gate had run for its idle time: $build"
echo 'keep-main-attnd: OK'
