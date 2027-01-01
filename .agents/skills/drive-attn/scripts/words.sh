#!/usr/bin/env bash
attn_cli=./attn
OUT=
CODE=0

_now() { if [ -n "${EPOCHREALTIME:-}" ]; then echo $((${EPOCHREALTIME/[.,]/} / 1000)); else echo $(($(date +%s) * 1000)); fi; }

_open_seeds() {
  local listed
  listed=$("$attn_cli" seed ls --json 2> /dev/null) || return 1
  jq -r '.seeds[]? | select(.status | IN("harvested", "withered") | not) | .id' <<< "$listed"
}
_wither_planted() {
  local seed planted
  [ -f "$RUN/seeds" ] || return 0
  for _ in 1 2 3 4; do
    planted=$(_open_seeds | grep -vxFf "$RUN/seeds") || return 0
    for seed in $planted; do "$attn_cli" seed wither "$seed" -m "The check is done" --force > /dev/null 2>&1 < /dev/null; done
  done
}

_begin() {
  FEATURE=$1
  READY=
  APP=
  BAD=0
  RUN=$(mktemp -d "/tmp/drive-$1.XXXX") || exit 2
  RUN=$(cd "$RUN" && pwd -P) || exit 2
  SETTINGS=$RUN/settings-of-setup
  : > "$RUN/sessions"
  { echo none; _open_seeds; } > "$RUN/seeds" || rm -f "$RUN/seeds"
  : > "$SETTINGS"
  trap _end EXIT
  echo "$1"
  set -e
}

_ready() {
  READY=1
  SETTINGS=$RUN/settings-of-check
  : > "$SETTINGS"
  set +e
}

_end() {
  _wither_planted
  _restore "$SETTINGS"
  _restore "$RUN/settings-of-setup"
  while read -r session; do wsctl rm-session --id "$session" > /dev/null 2>&1 < /dev/null; done < "$RUN/sessions"
  rm -rf "$RUN"
  [ -z "$READY" ] || return
  echo "  ✗ the setup of $FEATURE stopped, so no check ran"
  exit 2
}

_check() {
  local started status
  started=$(_now)
  (set -e; "$2") > "$RUN/out" 2>&1
  status=$?
  _restore "$SETTINGS"
  : > "$SETTINGS"
  if [ "$status" = 0 ]; then
    printf '  ✓ %s  (%d ms)\n' "$1" $(($(_now) - started))
    return
  fi
  BAD=1
  printf '  ✗ %s  (%d ms)\n' "$1" $(($(_now) - started))
  sed 's/^/      /' "$RUN/out"
  [ -z "$APP" ] || (relaunch)
}

_restore() {
  while IFS='=' read -r name value; do "$attn_cli" settings set "$name" "$value" > /dev/null 2>&1 < /dev/null; done < "$1"
}

_fail() {
  echo "$1" >&2
  if [ -n "${2:-}" ]; then printf '%s\n' "$2" | tail -n 12 | cut -c 1-300 | sed 's/^/  | /' >&2; fi
  exit 1
}

_until() {
  local end=$((SECONDS + ${WITHIN:-15}))
  until "$@"; do
    [ "$SECONDS" -lt "$end" ] || return 1
    sleep 0.1
  done
}

_has() { [[ "$OUT" == *"$1"* ]]; }
_output_has() { local want=$1; shift; run "$@"; _has "$want"; }
_peek() { OUT=$("$attn_cli" agent peek "$1" 2> /dev/null); }
_peek_has() { _peek "$1" && _has "$2"; }
_settled() { _peek "$1" && _has "state:" && ! _has "state: working" && ! _has "state: launching"; }
_start() {
  local id
  [ -z "$APP" ] || leave_home > /dev/null
  OUT=$(wsctl add-session --label "$1" --cwd "$2" --agent "$3" 2>&1) || _fail "$1 did not start" "$OUT"
  id=$(id_in '[0-9a-f]{8}-[0-9a-f-]{27}') || exit 1
  closes "$id"
  if [ "$3" != shell ]; then settle "$id"; fi
  echo "$id"
}

folder() { mktemp -d "$RUN/folder.XXXX"; }
agent() { _start "$1" "$2" "${3:-claude}"; }
shell() { _start "$1" "${2:-/tmp}" shell; }
closes() { echo "$1" >> "$RUN/sessions"; }
settle() { _until _settled "$1" || _fail "$1 never settles" "$OUT"; }
say() { settle "$1"; wsctl input --id "$1" --text "$2" --enter > /dev/null; }
types() { wsctl input --id "$1" --text "$2" > /dev/null; }
sees() { _until _peek_has "$1" "$2" || _fail "$1 never shows: $2" "$OUT"; }

run() { CODE=0; OUT=$("$@" 2>&1) || CODE=$?; }
attn() { run "$attn_cli" "$@"; }
prints() { _has "$1" || _fail "does not print: $1" "$OUT"; }
lacks() { ! _has "$1" || _fail "prints: $1" "$OUT"; }
exits() { [ "$CODE" = "$1" ] || _fail "exits $CODE, not $1" "$OUT"; }
becomes() { local want=$1; shift; _until _output_has "$want" "$@" || _fail "never prints: $want" "$OUT"; }
setting() {
  grep -q "^$1=" "$SETTINGS" || echo "$1=$("$attn_cli" settings get "$1" 2> /dev/null)" >> "$SETTINGS"
  attn settings set "$1" "$2"
  exits 0
}
id_in() { grep -oE -m 1 "$1" <<< "$OUT" | head -1 | grep . || _fail "nothing matches: $1" "$OUT"; }
session() { wsctl list 2> /dev/null | jq -r --arg id "$1" ".sessions[] | select(.id == \$id) | $2"; }
desktop_of() { wsctl list 2> /dev/null | jq -r --arg id "$1" '.desktops[] | select(any(.panes[]; .session_id == $id)) | .id'; }
there() { _until test -e "$1" || _fail "missing: $1"; }
gone() { _until test ! -e "$1" || _fail "still there: $1"; }

_bridge() { OUT=$(bridge "$@" 2>&1); }
_target() { jq -nc --arg key "$1" --argjson more "${2:-null}" '{target: {key: $key}} + $more'; }
_state_is() { _bridge state "{\"of\": \"$1\"}" && jq -e "$2" <<< "$OUT" > /dev/null; }
_name_is() { _bridge find "$(_target "$1")" && [[ "$(jq -r .name <<< "$OUT")" == $2 ]]; }
_has_state() { _bridge tree && jq -e --arg key "$1" --arg state "$2" 'any(.. | objects; .key == $key and ((.states // []) | index($state)))' <<< "$OUT" > /dev/null; }
_value() { jq -er --arg key "$1" 'first(.. | objects | select(.key == $key)) | .value // ""' <<< "$OUT"; }
_reads() {
  local value
  _bridge tree && value=$(_value "$1") && [[ "$value" == $2 ]]
}

app() {
  _bridge --wait-ready ping || _fail "the app does not answer; launch it with: bridge --launch --wait-ready ping" "$OUT"
  APP=1
  if _bridge find "$(_target whats-new-dialog)" && [ "$OUT" != null ]; then
    key escape
    hides whats-new-dialog
  fi
}
_is_above() { _bridge tree && jq -e --arg first "$1" --arg second "$2" '[.. | objects | .key? // empty] | index($first) as $a | index($second) as $b | $a != null and $b != null and $a < $b' <<< "$OUT" > /dev/null; }
to_end() { run wsctl request --event profile_action_result --json "$(wsctl list 2> /dev/null | jq -c --arg id "$1" '{cmd: "desktop_reorder", request_id: "drive", desktop_id: $id, previous_desktop_id: ([.desktops | sort_by(.order_key)[].id | select(. != $id)] | last)}')"; }
_put_order_back() {
  local id
  for id in $ORDER; do to_end "$id"; done
}
keep_order() {
  ORDER=$(wsctl list 2> /dev/null | jq -r '.desktops | sort_by(.order_key)[].id')
  trap _put_order_back EXIT
}
leave_home() {
  _state_is window '.current_desktop | endswith("/home")' || return 0
  key desktop.select1
  state window '.current_desktop | endswith("/home") | not'
}
relaunch() {
  _bridge --fresh-launch --wait-ready ping || _fail "the app did not come back" "$OUT"
  if declare -F opened > /dev/null; then opened; fi
}

restart_daemon() {
  local installed
  installed=$("$attn_cli" instance resolve --field appCli)
  WITHIN=60 becomes '"status": "started"' eval "'$installed' daemon stop && env $* '$installed' daemon ensure"
  [ -z "$APP" ] || WITHIN=15 state connection '. == "Connected"'
}

key() {
  local chord=$1
  if [[ $1 =~ ^[a-z][A-Za-z]*\.[a-z][A-Za-z0-9]*$ ]]; then chord=$(_chord "$1") || _fail "$1 has no key on $(uname -s)"; fi
  _bridge key "$(jq -nc --arg chord "$chord" '{chord: $chord}')" || _fail "key $1" "$OUT"
}
text() { _bridge type "$(jq -nc --arg text "$1" '{text: $text}')" || _fail "text $1" "$OUT"; }
pick() {
  key ui.commandPalette
  text "$1"
  press "palette.row.command:$2"
}
press() { _bridge press "$(_target "$1" '{"timeout_ms": 5000}')" || _fail "press $1" "$OUT"; }
hover() { _bridge hover "$(_target "$1" '{"timeout_ms": 5000}')" || _fail "hover $1" "$OUT"; }
drag() { _bridge drag "$(_target "$1" "{\"by\": [$2, $3], \"timeout_ms\": 5000}")" || _fail "drag $1" "$OUT"; }
shows() { _bridge wait "$(_target "$1" '{"timeout_ms": 5000}')" || _fail "not shown: $1" "$OUT"; }
hides() { _bridge wait "$(_target "$1" '{"gone": true, "timeout_ms": 5000}')" || _fail "still shown: $1" "$OUT"; }
named() { WITHIN=${WITHIN:-5} _until _name_is "$1" "$2" || _fail "$1 is not named: $2" "$OUT"; }
marked() { WITHIN=${WITHIN:-5} _until _has_state "$1" selected || _fail "not the highlighted row: $1" "$(jq -c '[.. | objects | select((.states // []) | index("selected")) | .key]' <<< "$OUT")"; }
is() { WITHIN=${WITHIN:-5} _until _has_state "$1" "$2" || _fail "$1 is not $2" "$(jq -c --arg state "$2" '[.. | objects | select((.states // []) | index($state)) | .key]' <<< "$OUT")"; }
reads() { WITHIN=${WITHIN:-5} _until _reads "$1" "$2" || _fail "$1 does not read: $2" "$(_value "$1")"; }
above() { WITHIN=${WITHIN:-5} _until _is_above "$1" "$2" || _fail "$1 is not above $2" "$(jq -c "[.. | objects | .key? // empty | select(. == \"$1\" or . == \"$2\")]" <<< "$OUT")"; }
state() { WITHIN=${WITHIN:-5} _until _state_is "$1" "$2" || _fail "the $1 state is not: $2" "$OUT"; }
_within() { _bridge tree && jq -e --arg key "$1" --arg text "$2" 'any(.. | objects | select(.key? == $key) | .. | objects; ((.name // "") + "\n" + (.value // "")) | contains($text))' <<< "$OUT" > /dev/null; }
_without() { ! _within "$1" "$2"; }
holds() { WITHIN=${WITHIN:-5} _until _within "$1" "$2" || _fail "$1 does not hold: $2" "$(jq -c --arg key "$1" '.. | objects | select(.key? == $key) | [.. | objects | .name, .value | strings]' <<< "$OUT")"; }
omits() { WITHIN=${WITHIN:-5} _until _without "$1" "$2" || _fail "$1 still holds: $2"; }
page() {
  key ui.openSettings
  press "settings.nav.$1"
  state settings ".open and .activeSection == \"$1\""
}
unfold() {
  shows "$1"
  _has_state "$1" expanded || press "$1"
  is "$1" expanded
}
onscreen() { _bridge state "$(jq -nc --arg id "$1" '{of: "window", expect: {on_screen: $id}, timeout_ms: 5000}')" || _fail "$1 is not on screen" "$OUT"; }
