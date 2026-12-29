#!/usr/bin/env bash
set -u
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
only=
case $#:${2:-} in
  1:) ;;
  3:--only) only=$3 ;;
  *) echo "usage: drive.sh <feature> [--only <words of a title>]" >&2; exit 2 ;;
esac
feature=$1
checks=$here/features/$feature.drive
[ -f "$checks" ] || { echo "no checks at $checks" >&2; exit 2; }

OUT= CODE=0
fail() { printf '%s\n' "$1"; printf '%s\n' "$OUT" | tail -n 12 | sed 's/^/  | /'; exit 1; }
wait_until() {
  local end=$((SECONDS + ${WITHIN:-10}))
  until "$@"; do [ "$SECONDS" -lt "$end" ] || return 1; sleep 0.1; done
}
run() { CODE=0; OUT=$(trap - ERR; "$@" 2>&1) || CODE=$?; [ "$CODE" != 127 ] || fail "cannot run: $*"; }
exits() { [ "$CODE" = "$1" ] || fail "exits $CODE, not $1"; }
prints() { [[ "$OUT" == *"$1"* ]] || fail "does not print: $1"; }
lacks() { [[ "$OUT" != *"$1"* ]] || fail "prints: $1"; }
_run_prints() { local want=$1; shift; run "$@"; [[ "$OUT" == *"$want"* ]]; }
becomes() { local want=$1; shift; wait_until _run_prints "$want" "$@" || fail "never prints: $want"; }

[ ! -f "$here/words.sh" ] || . "$here/words.sh"

script=$(awk -v q="'" '
  /^drive "/ {
    if (n++) print "}"
    sub(/^drive "/, ""); sub(/"[ \t]*$/, ""); gsub(q, q "\\" q q)
    print "titles+=(" q $0 q ")"; print "check_" (n - 1) "() {\n:"; next
  }
  !n { setup = setup $0 "\n"; next }
  { print }
  END { if (n) print "}"; printf "setup() {\n:\n%s}\n", setup }
' "$checks")
titles=()
eval "$script" || { echo "$checks is not valid bash" >&2; exit 2; }
set -E
trap 'echo "the setup of $feature failed, so no check ran: $BASH_COMMAND" >&2; exit 2' ERR
setup
trap - ERR
set +E

echo "$feature"
ran=0 bad=0 n=0
while [ "$n" -lt "${#titles[@]}" ]; do
  title=${titles[$n]} check=check_$n n=$((n + 1))
  [[ "$title" == *"$only"* ]] || continue
  ran=$((ran + 1))
  said=$(set -E; trap 'echo "failed: $BASH_COMMAND"; exit 1' ERR; "$check" 2>&1)
  if [ $? = 0 ]; then
    echo "  ✓ $title"
  else
    bad=$((bad + 1))
    echo "  ✗ $title"
    printf '%s\n' "$said" | sed 's/^/      /'
  fi
done
[ "$ran" -gt 0 ] || { echo "  no title contains: $only"; exit 2; }
[ "$bad" = 0 ]
