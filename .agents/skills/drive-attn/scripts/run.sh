#!/usr/bin/env bash
set -euo pipefail

usage="usage: run.sh NAME [--display] [--emulator AVD] 'bash commands'"
name=${1:?"$usage"}
shift
case "$name" in
  default|none|dev) echo "drive-attn: choose a fresh name, not $name" >&2; exit 2 ;;
esac
[[ $# -gt 0 && $name =~ ^[a-z0-9][a-z0-9-]{0,15}$ ]] || { echo "$usage" >&2; exit 2; }
display="" avd=""
if [[ ${1:-} = --display ]]; then display=yes; shift; fi
if [[ ${1:-} = --emulator ]]; then avd=${2:?name the Android virtual device}; shift 2; fi
[[ $# = 1 ]] || { echo "drive-attn: pass one Bash script after the options" >&2; exit 2; }
if [[ -n $display$avd && $(uname -s) != Linux ]]; then
  echo "drive-attn: --display and --emulator need Linux" >&2
  exit 2
fi
cd "$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
scripts=.agents/skills/drive-attn/scripts
work=$(mktemp -d /tmp/drive-attn-toolhome.XXXXXXXX)
echo "$name" > "$work/instance"
worker=(bash "$scripts/write-env.sh" "$work" "$display" "$avd" "$1")

if [[ $(uname -s) = Linux ]]; then
  echo "$$" > "$work/owner"
  export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$UID}
  unit_args=(-E PATH -E HOME)
  for var in XDG_DATA_HOME XDG_CONFIG_HOME ANDROID_HOME ANDROID_AVD_HOME ANDROID_SERIAL ADB_SERVER_SOCKET HANDSET ATTN_TEST_ACCOUNTS SSH_AUTH_SOCK; do
    if [[ -n ${!var:-} ]]; then unit_args+=(-E "$var"); fi
  done
  if [[ -n $avd ]]; then
    mkdir "$work/android"
    unit_args+=(-p "BindPaths=$work/android:/tmp/android-$(id -un)")
    unit_args+=(-p "ExecStop=/bin/bash $scripts/clean.sh $work --stop-emulator")
  fi
  exec systemd-run --user --pipe --collect --wait --quiet --same-dir --expand-environment=no "${unit_args[@]}" \
    -p "ExecStopPost=/bin/bash $scripts/clean.sh $work" \
    bash -c '
      pidwait -F "$1" &
      shift
      "$@" <&0 &
      wait -n
    ' bash "$work/owner" "${worker[@]}"
fi

set -m
mkfifo "$work/owner"
exec 3<> "$work/owner"
(
  trap '' HUP INT TERM
  if read -r pid; then
    cat >/dev/null
    kill -KILL -- "-$pid" 2>/dev/null || true
  fi
  exec bash "$scripts/clean.sh" "$work"
) < "$work/owner" 3>&- &
watcher=$!
"${worker[@]}" <&0 &
command=$!
status=0
wait "$command" || status=$?
exec 3>&-
wait "$watcher"
exit "$status"
