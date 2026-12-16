#!/bin/bash
# Proves macvm's holder, sharing and reaper promises on this Mac with short limits.
# Each phase boots real VMs and prints what happened; run one at a time.
#
#   verify.sh sharing          limits, joining, --alone, macvm stop
#   verify.sh killed           a holder killed mid-job; the stopped holder's next call
#   verify.sh in-use           working attn holder and guest work hold a VM, then it stops
#   verify.sh attn CHECKOUT    two agents drive and record attn at once through scripts/vm
#   verify.sh launchd          the installed launchd job stops a quiet VM (real 15m limit)
#
# Phases other than launchd stop the launchd reaper for their duration, so that only
# passes run here with short limits act, and restore it on exit. Run `in-use` from
# inside an attn session that is working (a foreground tool call of a running turn).
# Refuses to run while another agent has a macvm VM.
set -uo pipefail

work="$(mktemp -d)"
holders=""
label="dev.attn.macvm-reap"
plist="$HOME/Library/LaunchAgents/$label.plist"
domain="gui/$(id -u)"
reaper_off=0
here="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
mkdir -p "$work/bin" && ln -s "$here/../macvm" "$work/bin/macvm"
export PATH="$work/bin:$PATH"

say() { printf '\n=== %s\n' "$*"; }
fail() {
    printf 'VERIFY FAILED: %s\n' "$*"
    macvm ls
    exit 1
}
cleanup() {
    local pid
    for pid in $holders; do kill "$pid" 2>/dev/null || true; done
    if [ "$reaper_off" = 1 ]; then launchctl bootstrap "$domain" "$plist" || true; fi
    /bin/rm -rf "$work"
}
trap cleanup EXIT

stop_launchd_reaper() {
    launchctl bootout "$domain/$label" || true
    reaper_off=1
}

start_holder() { # name; sets HOLDER_PID_<name>
    mkfifo "$work/$1.in" "$work/$1.out"
    env -u ATTN_INSIDE_APP -u ATTN_WRAPPER_PATH python3 -I "$here/verify-holder.py" "$work" "$1" &
    holders="$holders $!"
    printf -v "HOLDER_PID_$1" '%s' "$!"
    echo "holder $1 is pid $!"
}
as() { # name command...; prints the output, returns its exit code
    local name="$1" output code
    shift
    printf '%s\n' "$*" >"$work/$name.in"
    output="$(cat "$work/$name.out")"
    printf '[%s] $ %s\n%s\n' "$name" "$*" "$output"
    code="$(printf '%s' "$output" | tail -1 | sed -n 's/^\[exit \([0-9]*\)\]$/\1/p')"
    return "${code:-1}"
}

up_as() { # name [env...]; prints the VM name
    local name="$1"
    shift
    as "$name" "$* macvm up" | tee /dev/stderr | grep -E '^macvm-[0-9]+$' | tail -1
}

no_clones_running() {
    local left
    left="$(macvm ls | awk '$1 ~ /^macvm-[0-9]/ && $2 == "running"')"
    [ -z "$left" ] || fail "macvm VMs are running; finish or stop them first: $left"
}

reap_until_gone() { # vm seconds [env...]
    local vm="$1" deadline=$((SECONDS + $2))
    shift 2
    while [ "$SECONDS" -lt "$deadline" ]; do
        env "$@" macvm reap
        macvm ls | awk -v vm="$vm" '$1 == vm { found = 1 } END { exit !found }' || return 0
        sleep 5
    done
    fail "$vm was not stopped within the window"
}

phase_sharing() {
    no_clones_running
    stop_launchd_reaper
    for h in a b c d; do start_holder "$h"; done
    say "A second up from one holder returns the same VM; a second holder joins it"
    as a macvm up || fail "up a"
    vm1="$(up_as a)"
    as b MAX_HOLDERS_PER_VM=2 macvm up || fail "up b"
    say "--alone takes the other slot and refuses joiners"
    as c macvm up --alone || fail "up c"
    vm2="$(macvm ls | awk -v one="$vm1" '$1 ~ /^macvm-[0-9]/ && $2 == "running" && $1 != one {print $1; exit}')"
    macvm ls
    say "A third holder past SLOTS and MAX_HOLDERS_PER_VM waits, then fails naming the limits"
    if as d MAX_HOLDERS_PER_VM=2 UP_WAIT_LIMIT=20s macvm up; then fail "up d should have failed"; fi
    say "macvm stop stops a held VM and names its holders; the holder's next call names the stop"
    macvm stop "$vm1"
    if as a macvm exec /usr/bin/true; then fail "a should hold no VM"; fi
    macvm stop "$vm2"
    macvm ls
}

phase_killed() {
    no_clones_running
    stop_launchd_reaper
    local limits=(WARM_LIMIT=30s QUIET_LIMIT=30s WORK_AGE_LIMIT=45s)
    start_holder k
    say "A holder starts a long guest job and is killed mid-job"
    vm="$(up_as k)"
    (printf 'macvm exec sleep 600\n' >"$work/k.in") &
    sleep 3
    macvm ls
    kill -9 "$HOLDER_PID_k"
    echo "killed holder pid $HOLDER_PID_k by its captured PID"
    env "${limits[@]}" macvm reap
    say "The claim is gone; the orphaned guest job holds the VM until the work age limit"
    env "${limits[@]}" macvm ls
    say "Past the work age limit the VM is quiet and the reaper stops it"
    reap_until_gone "$vm" 180 "${limits[@]}"
    tail -1 "$HOME/.local/state/macvm/stops.log"
    macvm ls

    say "A live quiet holder loses its VM at QUIET_LIMIT and its next call names the stop"
    start_holder q
    vm="$(up_as q)"
    reap_until_gone "$vm" 120 QUIET_LIMIT=20s
    if as q macvm exec /usr/bin/true; then fail "q should hold no VM"; fi
    macvm ls
}

phase_in_use() {
    no_clones_running
    stop_launchd_reaper
    local limits=(WARM_LIMIT=20s QUIET_LIMIT=20s)
    say "A working attn holder keeps its VM past the quiet limit"
    [ "${ATTN_INSIDE_APP:-}" = 1 ] || fail "run this phase from a working attn session"
    vm="$(macvm up)"
    for _ in 1 2 3 4 5 6 7 8; do
        env "${limits[@]}" macvm reap
        sleep 5
    done
    env "${limits[@]}" macvm ls
    macvm ls | awk -v vm="$vm" '$1 == vm { found = 1 } END { exit !found }' || fail "$vm stopped while its holder was working"
    macvm down

    say "Guest work keeps a VM with a quiet holder past the quiet limit, then it stops"
    start_holder p
    vm="$(up_as p)"
    (printf 'macvm exec sleep 90\n' >"$work/p.in"; cat "$work/p.out" >/dev/null) &
    local job=$!
    sleep 3
    for _ in 1 2 3 4 5 6; do
        env "${limits[@]}" macvm reap
        sleep 5
    done
    env "${limits[@]}" macvm ls
    macvm ls | awk -v vm="$vm" '$1 == vm { found = 1 } END { exit !found }' || fail "$vm stopped while the guest had work"
    wait "$job"
    say "The work ended; the VM is now quiet"
    reap_until_gone "$vm" 120 "${limits[@]}"
    tail -1 "$HOME/.local/state/macvm/stops.log"
    macvm ls
}

phase_attn() {
    local checkout="$1"
    no_clones_running
    stop_launchd_reaper
    local out
    out="$(pwd)/verify-attn-out"
    mkdir -p "$out"
    start_holder one
    start_holder two
    say "Two agents, two instances, one VM"
    as one "cd '$checkout' && scripts/vm --instance vm-verify-1 up" || fail "up one"
    as two "cd '$checkout' && scripts/vm --instance vm-verify-2 up" || fail "up two"
    macvm ls
    say "Sessions in each instance"
    as one "cd '$checkout' && scripts/vm --instance vm-verify-1 drive create_session '{\"label\":\"one\",\"cwd\":\"/Users/admin\",\"agent\":\"shell\"}'" || fail "drive one"
    as two "cd '$checkout' && scripts/vm --instance vm-verify-2 drive create_session '{\"label\":\"two\",\"cwd\":\"/Users/admin\",\"agent\":\"shell\"}'" || fail "drive two"
    say "Recording at once: the second waits for the first"
    (as one "cd '$checkout' && scripts/vm --instance vm-verify-1 record 15 '$out/one.mp4'") &
    local first=$!
    (sleep 2; as two "cd '$checkout' && scripts/vm --instance vm-verify-2 record 15 '$out/two.mp4'") &
    local second=$!
    wait "$first" "$second"
    for clip in one two; do
        printf '%s: ' "$clip"
        ffprobe -v error -select_streams v -show_entries format=duration:stream=width,height -of csv=p=0 "$out/$clip.mp4" | tr '\n' ' '
        echo
        ffmpeg -v error -y -ss 5 -i "$out/$clip.mp4" -frames:v 1 "$out/$clip.png"
    done
    say "One agent's down leaves the other driving and recording"
    as one "cd '$checkout' && scripts/vm --instance vm-verify-1 down" || fail "down one"
    as two "cd '$checkout' && scripts/vm --instance vm-verify-2 drive ping" || fail "drive after down"
    as two "cd '$checkout' && scripts/vm --instance vm-verify-2 record 5 '$out/two-after.mp4'" || fail "record after down"
    as two "cd '$checkout' && scripts/vm --instance vm-verify-2 down" || fail "down two"
    macvm ls
    vm="$(macvm ls | awk '$1 ~ /^macvm-[0-9]/ && $2 == "running" {print $1; exit}')"
    if [ -n "$vm" ]; then macvm stop "$vm"; fi
    macvm ls
    echo "clips in $out"
}

phase_launchd() {
    no_clones_running
    say "The launchd job is loaded"
    launchctl print "$domain/$label" | grep -E 'state =|program =|run interval|runs =|last exit'
    start_holder w
    vm="$(up_as w)"
    as w macvm down
    say "Waiting for the launchd job alone to stop $vm at the real WARM_LIMIT"
    macvm ls
    local deadline=$((SECONDS + 1200))
    while macvm ls | awk -v vm="$vm" '$1 == vm { found = 1 } END { exit !found }'; do
        [ "$SECONDS" -lt "$deadline" ] || fail "launchd did not stop $vm within 20m"
        sleep 15
    done
    launchctl print "$domain/$label" | grep -E 'state =|runs =|last exit'
    tail -1 "$HOME/.local/state/macvm/stops.log"
    macvm ls
}

case "${1:-}" in
sharing) phase_sharing ;;
killed) phase_killed ;;
in-use) phase_in_use ;;
attn) phase_attn "$2" ;;
launchd) phase_launchd ;;
*)
    sed -n 2,14p "$0"
    exit 2
    ;;
esac
say "PASS: $1"
