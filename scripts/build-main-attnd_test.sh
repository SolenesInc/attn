#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ "$(uname -s)" = Linux ] || { echo 'build-main-attnd: gates start it on Linux only'; exit 0; }
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-build-main-attnd-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" XDG_CACHE_HOME="$work/cache" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 BUILT="$work/built" SHARED="$work/shared"
fail() { echo "$1" >&2; cat "$XDG_CACHE_HOME/attn/main-clone.log" >&2 || true; exit 1; }
: >"$BUILT"
mkdir -p "$HOME/.local/share/mbx/bin"
cat >"$HOME/.local/share/mbx/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "${PWD##*/} $1 $(cat version) shared:$MBX_SHARED_INCREMENTAL as the gate:${MBX_INCREMENTAL-}${MBX_SHARE_OUT_DIR-}${MBX_SHARE_WORKSPACE_ROOT-}" >>"$SHARED"
EOF
chmod +x "$HOME/.local/share/mbx/bin/cargo"
export MBX_INCREMENTAL=1 MBX_SHARE_OUT_DIR=0 MBX_SHARE_WORKSPACE_ROOT=0

git init -q --bare -b main "$work/origin"
git clone -q "$work/origin" "$work/landing" 2>/dev/null
cd "$work/landing"
git config user.name test
git config user.email test@example.invalid
mkdir -p scripts/lib rust native .githooks
cp "$root/scripts/build-main-attnd" scripts/
cp "$root/.githooks/post-checkout" .githooks/
sed -i 's/^memory_for_two_builds_gb=.*/memory_for_two_builds_gb=${FREE_MEMORY_WANTED:-0}/' scripts/build-main-attnd
cp "$root/scripts/lib/"{libghostty-vt,lock-fd,machine-cargo,machine-clone,sha256}.sh scripts/lib/
cat >scripts/lib/rust-build-store.sh <<'EOF'
echo "$* $(cat rust/version) in place:$ATTN_RUST_ATTND_IN_PLACE $ATTN_RUST_ATTND_PROFILE nice:$(nice)" >>"$BUILT"
EOF
printf '#!/bin/sh\n' >scripts/build-libghostty-vt.sh
chmod +x scripts/build-libghostty-vt.sh
land() {
  echo "$1" | tee rust/version >native/version
  git add .
  git commit -qm "$1"
  git push -q origin HEAD:main
}
land one

mkfifo "$work/push"
sh -c "read -r _ <$work/push" &
landing=$!
scripts/build-main-attnd "$landing" &
first=$!
scripts/build-main-attnd "$landing" &
second=$!
land two
echo unpushed >rust/version
echo >"$work/push"
wait "$first" "$second" || fail 'a build failed'
[ "$(sort -u "$BUILT")" = 'provide rust-attnd two in place:1 debug nice:19' ] || fail "after the push this was built: $(cat "$BUILT")"
[ "$(cut -d' ' -f1-3 "$SHARED" | LC_ALL=C sort -u | tr '\n' ';')" = 'native clippy two;native test two;rust build two;rust check two;' ] && ! grep -v ' shared:1 as the gate:$' "$SHARED" || fail "after the push this was shared: $(cat "$SHARED")"

: >"$BUILT"
FREE_MEMORY_WANTED=1000000 scripts/build-main-attnd "$landing" || fail 'too little memory is not a success'
[ ! -s "$BUILT" ] || fail 'it built with too little memory left for the build of a gate'

land three
rm "$BUILT"
mkfifo "$BUILT"
git config core.hooksPath "$PWD/.githooks"
git worktree add -q --detach "$work/worktree"
read -r built <"$BUILT"
[[ "$built" == *' three '* ]] || fail "a new worktree started this build: $built"
rm "$BUILT"
: >"$BUILT"
scripts/build-main-attnd || fail 'a main that is built already is not a success'
[ ! -s "$BUILT" ] || fail 'it built a main again that had not moved'
echo 'build-main-attnd: OK'
