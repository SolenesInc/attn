#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-in-gate-clone-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" XDG_CACHE_HOME="$work/cache" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
clone="$XDG_CACHE_HOME/attn/gate-clone-trial-cargo"
in_clone() { "$root/scripts/in-gate-clone" trial "$@"; }
fail() { echo "$1" >&2; exit 1; }

git init -q "$work/repo"
cd "$work/repo"
git config user.name test
git config user.email test@example.invalid
mkdir -p rust/src native
printf '/rust/target/\n/native/target/\n' >.gitignore
touch rust/Cargo.toml native/Cargo.toml
printf 'one\n' >rust/src/edited
printf 'same\n' >rust/src/kept
git add .
git commit -qm first
git worktree add -q "$work/other"

[ "$(in_clone cat rust/src/edited)" = one ] || fail 'the command did not see the commit'
in_clone sh -c 'mkdir -p rust/target native/target && echo built | tee native/target/state >rust/target/state'

cd "$work/other"
printf 'two\n' >rust/src/edited
git commit -qam second
in_clone sh -c '
  [ "$(cat rust/src/edited)" = two ] || { echo "another worktree got the files of the last one" >&2; exit 1; }
  [ "$(cat rust/target/state native/target/state)" = "built
built" ] || { echo "what the last gate built is gone" >&2; exit 1; }
  [ -n "$(find rust/src/edited -newer rust/target/state)" ] || { echo "a changed file is not newer than what the last gate built" >&2; exit 1; }
  [ -z "$(find rust/src/kept -newer rust/target/state)" ] || { echo "a file that did not change was written again" >&2; exit 1; }
'

in_clone sh -c 'echo half >rust/src/edited; rm rust/src/kept; echo left >rust/src/left; echo half >.git/index.lock'
mkdir -p "$clone.new"
in_clone sh -c '[ "$(cat rust/src/edited rust/src/kept)" = "two
same" ] && [ ! -e rust/src/left ]' || fail 'a gate that was stopped left a clone that the next one could not use'

mv "$clone/rust/target" "$work/managed" && ln -s "$work/managed" "$clone/rust/target"
in_clone sh -c '[ -f rust/target/state ] && [ ! -L rust/target ]' || fail 'the clone left its target folder where mbx deletes it'
if [ -w /proc/self/oom_score_adj ]; then [ "$(in_clone cat /proc/self/oom_score_adj)" = 500 ] || fail 'a build of a gate is not ended before an agent'; fi

mkdir "$work/limited"
in_clone sh -c 'cd rust/target && mkdir -p debug/incremental && cd debug/incremental && mkdir low-1 low-2 low-3 top-1 && touch -t 202601010000 low-1 top-1 && touch -t 202601020000 low-2'
cp -R "$root/scripts/in-gate-clone" "$root/scripts/lib" "$work/limited/"
sed -i.bak 's/^gate_clone_limit_gb=.*/gate_clone_limit_gb=0/' "$work/limited/lib/gate-clone.sh"
sed -i.bak 's/^is_over_gb() .*/is_over_gb() { [ -e "$2\/debug\/incremental\/low-1" ]; }/' "$work/limited/lib/machine-clone.sh"
bash "$work/limited/in-gate-clone" trial sh -c 'cd rust/target && [ "$(ls debug/incremental | tr "\n" " ")" = "low-2 low-3 top-1 " ] && [ -e state ]' || fail 'a folder over its limit lost more than the state that no build used'
cp "$root/scripts/lib/machine-clone.sh" "$work/limited/lib/"
bash "$work/limited/in-gate-clone" trial sh -c '[ -z "$(ls rust/target native/target | grep state)" ]' || fail 'a target folder over its limit was not emptied'

status=0
output="$(in_clone sh -c 'echo "error in $PWD/rust/src/edited"; exit 3' 2>&1)" || status=$?
[ "$status" = 3 ] || fail "a command that failed with 3 ended with $status"
[ "$output" = "error in $work/other/rust/src/edited" ] || fail "a failure does not name the file of the own worktree: $output"

mkdir -p "$HOME/.local/share/mise/command-wrappers/bin"
printf '#!/bin/sh\necho the cargo of mbx, views $MBX_TARGET_VIEWS\n' >"$HOME/.local/share/mise/command-wrappers/bin/cargo"
chmod +x "$HOME/.local/share/mise/command-wrappers/bin/cargo"
[ "$(in_clone sh -c 'cargo; echo "$ATTN_RUST_ATTND_IN_PLACE"')" = "the cargo of mbx, views false
$XDG_CACHE_HOME/attn/gate-clone-trial-mbx" ] || fail 'a machine with mbx did not build with it, in a clone of its own'
printf '#!/bin/sh\necho "$MBX_INCREMENTAL$MBX_SHARE_OUT_DIR$MBX_SHARE_WORKSPACE_ROOT,$MBX_TARGET_VIEWS"\n' >"$HOME/.local/share/mise/command-wrappers/bin/cargo"
with_mbx() { "$root/scripts/in-gate-clone" "$1" sh -c "$2"; }
shares=',false'
[ "$(uname -s)" = Linux ] || shares='100,false'
[ "$(with_mbx clippy cargo) $(with_mbx tests cargo)" = "100,false $shares" ] || fail 'not only the clone for the Rust tests on Linux takes shared crates'
with_mbx tests 'echo built >rust/target/state'
[ "$(with_mbx tests 'cat rust/target/state')" = built ] || fail 'the clone for the Rust tests lost what the last gate built'
if [ "$(uname -s)" = Linux ]; then
  with_mbx tests 'rm rust/target/.takes-shared-crates'
  [ "$(with_mbx tests 'ls rust/target')" = '' ] || fail 'the clone for the Rust tests kept what was built before it took shared crates'
fi
rm -r "$HOME/.local"

mkfifo "$work/started" "$work/finish-first" "$work/finish-second" "$work/says"
# Held open, or a read that comes while the gate before closes its end finds the end of the file.
exec 6<>"$work/started"
export ATTN_LAND_STEPS="$work/steps"
needing_free_memory_gb() {
  mkdir "$work/memory-$1"
  cp -R "$root/scripts/in-gate-clone" "$root/scripts/lib" "$work/memory-$1/"
  sed -i.bak "s/^memory_for_two_rust_builds_gb=.*/memory_for_two_rust_builds_gb=$1/" "$work/memory-$1/lib/rust-build-turn.sh"
  gate="$work/memory-$1/in-gate-clone"
}
start_a_gate_that_ends_with() {
  "$gate" trial sh -c "echo \"\$PWD\" >$work/started; cat $1" >/dev/null &
  started=$!
  read -r started_in <&6
}
the_last_gate_waits_until() {
  local finish="$1" purpose="$2" waits="$3" step="$4" line last
  : >"$ATTN_LAND_STEPS"
  "$gate" "$purpose" sh -c 'echo ran' >"$work/says" &
  last=$!
  exec 7<"$work/says"
  read -r line <&7
  [[ "$line" == *"$waits"* ]] || fail "the last gate did not say that it waits: $line"
  echo >"$finish"
  read -r line <&7
  [ "$line" = ran ] || fail "the last gate did not run after the one before: $line"
  wait "$last"
  grep -qE "^[0-9]+ [0-9]+ $step$" "$ATTN_LAND_STEPS" || fail "the steps of the gate have no '$step'"
}

needing_free_memory_gb 1000000
start_a_gate_that_ends_with "$work/finish-first"
the_last_gate_waits_until "$work/finish-first" other 'another build of Rust runs' 'wait for the Rust build turn'
wait "$started"

needing_free_memory_gb 0
start_a_gate_that_ends_with "$work/finish-first"
first=$started
[ "$started_in" = "$clone" ] || fail "the first gate runs in $started_in"
start_a_gate_that_ends_with "$work/finish-second"
second=$started
[ "$started_in" = "$clone-2" ] || fail "the second gate did not take the second clone but $started_in"
the_last_gate_waits_until "$work/finish-first" trial 'use both of' 'wait for gate-clone-trial-cargo'
echo >"$work/finish-second"
wait "$first" "$second"
echo 'in-gate-clone: OK'
