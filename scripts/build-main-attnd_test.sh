#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ "$(uname -s)" = Linux ] || { echo 'build-main-attnd: gates start it on Linux only'; exit 0; }
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-build-main-attnd-test.XXXXXX")" && pwd -P)"
background=""
trap '[ -z "$background" ] || kill -KILL -- "-$background" 2>/dev/null || true; rm -rf "$work"' EXIT
unset KILN KILN_HOME KILN_SERVER KILN_PRIORITY
PATH="$(IFS=:; rest=""; for d in $PATH; do [[ -n "$d" && ! -x "$d/kiln" ]] && rest="${rest:+$rest:}$d"; done; printf '%s' "$rest")"
export PATH
export HOME="$work/home" XDG_CACHE_HOME="$work/cache" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 BUILT="$work/built" SHARED="$work/shared"
fail() { echo "$1" >&2; cat "$XDG_CACHE_HOME/attn/main-clone.log" >&2 || true; exit 1; }
: >"$BUILT"
mkdir -p "$HOME/.local/share/mbx/bin"
cat >"$HOME/.local/share/mbx/bin/cargo" <<'EOF'
#!/usr/bin/env bash
[ -n "${MBX_SHARED_INCREMENTAL-}" ] || { echo "cargo $* $(cat version) in ${PWD#"$XDG_CACHE_HOME/attn/"} library:$(cat ../library)" >>"$BUILT"; exit; }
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
cp "$root/scripts/"{build-main-attnd,in-gate-clone} scripts/
cp "$root/.githooks/post-checkout" .githooks/
sed -i 's/^memory_for_two_builds_gb=.*/memory_for_two_builds_gb=${FREE_MEMORY_WANTED:-0}/' scripts/build-main-attnd
cp "$root/scripts/lib/"{gate-clone,gate-steps,kiln,libghostty-vt,lock-fd,machine-cargo,machine-clone,rust-build-turn,sha256}.sh scripts/lib/
sed -i 's/^memory_for_two_rust_builds_gb=.*/memory_for_two_rust_builds_gb=0/' scripts/lib/rust-build-turn.sh
cat >scripts/lib/rust-build-store.sh <<'EOF'
echo "$* $(cat rust/version) in ${PWD##*/} in place:${ATTN_RUST_ATTND_IN_PLACE##*/} $ATTN_RUST_ATTND_PROFILE nice:$(nice) for memory:$(cat /proc/self/oom_score_adj)" >>"$BUILT"
[ -z "${NEVER_ENDS:-}" ] || { echo $$ >"$BUILDING"; cat "$NEVER_ENDS"; }
EOF
printf 'check-rust:\n\t@echo "check-rust $$(cat rust/version) in $${PWD##*/}" >>"$$BUILT"\ncheck-native:\n\t@echo "check-native $$(cat native/version) in $${PWD##*/}" >>"$$BUILT"\n' >Makefile
touch rust/Cargo.toml native/Cargo.toml
printf '#!/bin/sh\necho built >library\n' >scripts/build-libghostty-vt.sh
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
[ "$(LC_ALL=C sort -u "$BUILT")" = 'cargo test --no-run --tests --workspace two in gate-clone-app-tests-mbx/native library:built
check-native two in gate-clone-app-clippy-mbx
check-rust two in gate-clone-clippy-mbx
provide rust-attnd two in gate-clone-tests-mbx in place:gate-clone-tests-mbx debug nice:19 for memory:1000' ] || fail "after the push this was built: $(cat "$BUILT")"
[ "$(cut -d' ' -f1-3 "$SHARED" | LC_ALL=C sort -u | tr '\n' ';')" = 'native clippy two;native test two;rust build two;rust check two;' ] && ! grep -v ' shared:1 as the gate:$' "$SHARED" || fail "after the push this was shared: $(cat "$SHARED")"

: >"$BUILT"
FREE_MEMORY_WANTED=1000000 scripts/build-main-attnd "$landing" || fail 'too little memory is not a success'
[ ! -s "$BUILT" ] || fail 'it built with too little memory left for the build of a gate'

land three
rm "$BUILT"
mkfifo "$BUILT"
exec 3<>"$BUILT"
git config core.hooksPath "$PWD/.githooks"
git worktree add -q --detach "$work/worktree"
exec 4<"$BUILT" 3>&-
for program in 'provide rust-attnd' check-rust 'cargo test --no-run --tests --workspace' check-native; do
  read -r built <&4 || built='none, it ended'
  [[ "$built" == "$program three "* ]] || fail "a new worktree started this build: $built"
done
exec 4<&-
rm "$BUILT"
: >"$BUILT"
scripts/build-main-attnd || fail 'a main that is built already is not a success'
[ ! -s "$BUILT" ] || fail 'it built a main again that had not moved'

land four
export BUILDING="$work/building" NEVER_ENDS="$work/never-ends"
mkfifo "$BUILDING" "$NEVER_ENDS"
exec 3<>"$BUILDING"
scripts/build-main-attnd "$landing" &
background=$!
exec 4<"$BUILDING" 3>&-
read -r building <&4 || fail 'the background build ended before it compiled'
exec 4<&-
mkfifo "$work/gate-runs" "$work/gate-ends"
exec 6<>"$work/gate-runs" 7<>"$work/gate-ends"
start_a_gate() {
  {
    scripts/in-gate-clone tests sh -c "echo \"\${PWD##*/} \$(cat rust/version)\" >$work/gate-runs; read -r _ <$work/gate-ends" >"$work/gate-runs" 2>&1 ||
      { echo 'a gate failed' >"$work/gate-runs"; exit 1; }
  } 6>&- 7>&- &
}
clones_of_two_gates() {
  for _ in 1 2; do
    read -r said <&6
    [[ "$said" != 'land: stopped the background build of main'* ]] || read -r said <&6
    echo "$said"
  done | LC_ALL=C sort | tr '\n' ';'
}
start_a_gate
first=$!
start_a_gate
second=$!
clones="$(clones_of_two_gates)"
unset NEVER_ENDS
[ "$clones" = 'gate-clone-tests-mbx four;gate-clone-tests-mbx-2 four;' ] || fail "two gates that met the background build ran in: $clones"
for process in "$background" "$building"; do
  [[ "$(ps -o stat= -p "$process")" == Z* || ! -e "/proc/$process" ]] || fail 'a process of the background build still runs beside the gate'
done
wait "$background" && fail 'the background build was not stopped'
background=""

: >"$BUILT"
scripts/build-main-attnd || fail 'a clone that a gate uses is not a success'
[ "$(cat "$BUILT")" = 'check-rust four in gate-clone-clippy-mbx
cargo test --no-run --tests --workspace four in gate-clone-app-tests-mbx/native library:built
check-native four in gate-clone-app-clippy-mbx' ] || fail "beside a gate, after a build that was stopped, this was built: $(cat "$BUILT")"
echo >&7
echo >&7
wait "$first" "$second" || fail 'the background build disturbed a gate'

setsid sleep infinity &
background=$!
echo "$background" >"$XDG_CACHE_HOME/attn/gate-clone-tests-mbx.lock"
start_a_gate
first=$!
start_a_gate
second=$!
clones="$(clones_of_two_gates)"
[ "$clones" = 'gate-clone-tests-mbx four;gate-clone-tests-mbx-2 four;' ] || fail "two gates after a build that was killed ran in: $clones"
kill -0 "$background" || fail 'a gate stopped a program that has the number of an earlier build'
echo >&7
echo >&7
wait "$first" "$second"

mkdir -p "$work/kiln-bin" "$work/kiln-home"
printf 'https://kiln.invalid\n' >"$work/kiln-home/server"
printf 'secret-key\n' >"$work/kiln-home/key"
printf '#!/usr/bin/env bash\nexit 0\n' >"$work/kiln-bin/kiln"
printf '#!/usr/bin/env bash\nexit 0\n' >"$work/kiln-bin/cargo"
chmod +x "$work/kiln-bin/kiln" "$work/kiln-bin/cargo"
land five
: >"$BUILT"
KILN_HOME="$work/kiln-home" PATH="$PATH:$work/kiln-bin" scripts/build-main-attnd || fail 'build-main-attnd with kiln configured failed'
[ ! -s "$BUILT" ] || fail "build-main-attnd still built local clones when kiln was configured: $(cat "$BUILT")"
echo 'build-main-attnd: OK'
