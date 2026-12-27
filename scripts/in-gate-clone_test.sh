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
mkdir -p rust/src
printf '/rust/target/\n/native/target/\n' >.gitignore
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
  [ rust/src/edited -nt rust/target/state ] || { echo "a changed file is not newer than what the last gate built" >&2; exit 1; }
  [ ! rust/src/kept -nt rust/target/state ] || { echo "a file that did not change was written again" >&2; exit 1; }
'

in_clone sh -c 'echo half >rust/src/edited; rm rust/src/kept; echo left >rust/src/left; echo half >.git/index.lock'
mkdir -p "$clone.new"
in_clone sh -c '[ "$(cat rust/src/edited rust/src/kept)" = "two
same" ] && [ ! -e rust/src/left ]' || fail 'a gate that was stopped left a clone that the next one could not use'

mkdir "$work/limited"
cp -R "$root/scripts/in-gate-clone" "$root/scripts/lib" "$work/limited/"
sed -i.bak 's/^gate_clone_limit_gb=.*/gate_clone_limit_gb=0/' "$work/limited/lib/gate-clone.sh"
bash "$work/limited/in-gate-clone" trial sh -c '[ ! -e rust/target ] && [ ! -e native/target ]' || fail 'a target folder over its limit was not emptied'

status=0
output="$(in_clone sh -c 'echo "error in $PWD/rust/src/edited"; exit 3' 2>&1)" || status=$?
[ "$status" = 3 ] || fail "a command that failed with 3 ended with $status"
[ "$output" = "error in $work/other/rust/src/edited" ] || fail "a failure does not name the file of the own worktree: $output"

mkdir -p "$HOME/.local/share/mise/command-wrappers/bin"
printf '#!/bin/sh\necho the cargo of mbx\n' >"$HOME/.local/share/mise/command-wrappers/bin/cargo"
chmod +x "$HOME/.local/share/mise/command-wrappers/bin/cargo"
[ "$(in_clone sh -c 'cargo; echo "$ATTN_RUST_ATTND_IN_PLACE"')" = "the cargo of mbx
$XDG_CACHE_HOME/attn/gate-clone-trial-mbx" ] || fail 'a machine with mbx did not build with it, in a clone of its own'
rm -r "$HOME/.local"

mkfifo "$work/started" "$work/finish" "$work/says"
export ATTN_LAND_STEPS="$work/steps"
gate="$root/scripts/in-gate-clone"
one_waits_for_the_other() {
  local purpose="$1" waits="$2" step="$3" line first second
  : >"$ATTN_LAND_STEPS"
  "$gate" trial sh -c "echo started >$work/started; cat $work/finish" >/dev/null &
  first=$!
  read -r line <"$work/started"
  "$gate" "$purpose" sh -c 'echo ran' >"$work/says" &
  second=$!
  exec 7<"$work/says"
  read -r line <&7
  [[ "$line" == *"$waits"* ]] || fail "the second gate did not say that it waits: $line"
  echo >"$work/finish"
  wait "$first"
  read -r line <&7
  [ "$line" = ran ] || fail "the second gate did not run after the first: $line"
  wait "$second"
  grep -qE "^[0-9]+ $step$" "$ATTN_LAND_STEPS" || fail "the steps of the gate have no '$step'"
}
one_waits_for_the_other trial 'another gate uses' 'wait for gate-clone-trial-cargo'
needing_free_memory_gb() {
  rm -rf "$work/memory-$1"
  mkdir "$work/memory-$1"
  cp -R "$root/scripts/in-gate-clone" "$root/scripts/lib" "$work/memory-$1/"
  sed -i.bak "s/^memory_for_two_rust_builds_gb=.*/memory_for_two_rust_builds_gb=$1/" "$work/memory-$1/lib/rust-build-turn.sh"
  gate="$work/memory-$1/in-gate-clone"
}
needing_free_memory_gb 1000000
one_waits_for_the_other other 'another build of Rust runs' 'wait for the Rust build turn'
needing_free_memory_gb 0
"$gate" trial sh -c "echo started >$work/started; cat $work/finish" >/dev/null &
first=$!
read -r line <"$work/started"
"$gate" other sh -c 'echo ran' >"$work/says" &
second=$!
read -r line <"$work/says"
[ "$line" = ran ] || fail "a gate waited for another although there is memory for both: $line"
wait "$second"
echo >"$work/finish"
wait "$first"
echo 'in-gate-clone: OK'
