#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check="$root/scripts/check-home-gateway-compat"
base="$root/internal/protocol/homegateway/schema.json"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-home-gateway-compat-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

fail() { echo "check-home-gateway-compat test: $1" >&2; exit 1; }

# edit <name> <js>: writes $work/<name>.json, the committed schema after the statement runs against `s`.
edit() {
  node -e 'const fs = require("fs"); const s = JSON.parse(fs.readFileSync(process.argv[1], "utf8")); eval(process.argv[2]); fs.writeFileSync(process.argv[3], JSON.stringify(s));' \
    "$base" "$2" "$work/$1.json"
}

refuses() {
  local name="$1" want="$2" status=0
  "$check" "$base" "$work/$name.json" 9 "${api:-9}" >"$work/out.txt" 2>"$work/err.txt" || status=$?
  [ "$status" = 1 ] || fail "$name: exit $status, want 1; stderr: $(cat "$work/err.txt")"
  grep -qF -- "$want" "$work/err.txt" || fail "$name: stderr does not name '$want': $(cat "$work/err.txt")"
}

accepts() {
  local name="$1" want="$2"
  "$check" "$base" "$work/$name.json" 9 "${api:-9}" >"$work/out.txt" 2>"$work/err.txt" || fail "$name: refused: $(cat "$work/err.txt")"
  grep -qF -- "$want" "$work/out.txt" || fail "$name: stdout does not name '$want': $(cat "$work/out.txt")"
}

edit unchanged ''
accepts unchanged "matches"

edit removed-field 'delete s.HomeGatewaySession.properties.title; s.HomeGatewaySession.required = s.HomeGatewaySession.required.filter(f => f !== "title")'
refuses removed-field "HomeGatewaySession.title: removed or renamed"

edit renamed-field 's.HomeGatewaySession.properties.name = s.HomeGatewaySession.properties.title; delete s.HomeGatewaySession.properties.title'
refuses renamed-field "HomeGatewaySession.title: removed or renamed"

edit changed-type 's.HomeGatewaySession.properties.offline = {type: "string"}'
refuses changed-type "HomeGatewaySession.offline: type changed"

edit became-required 's.HomeGatewaySession.required.push("host")'
refuses became-required "HomeGatewaySession.host: became required"

edit became-optional 's.HomeGatewaySession.required = s.HomeGatewaySession.required.filter(f => f !== "offline")'
refuses became-optional "HomeGatewaySession.offline: became optional"

edit added-required 's.HomeGatewaySession.properties.pinned = {type: "boolean"}; s.HomeGatewaySession.required.push("pinned")'
refuses added-required "HomeGatewaySession.pinned: added as required"

edit removed-member 's.HomeGatewaySessionState.enum = s.HomeGatewaySessionState.enum.filter(m => m !== "scheduled")'
refuses removed-member "HomeGatewaySessionState: member scheduled removed"

edit removed-message 'delete s.HomeGatewayRefused'
refuses removed-message "HomeGatewayRefused: removed"

edit added-optional 's.HomeGatewaySession.properties.pinned = {type: "boolean"}; s.HomeGatewaySessionState.enum.push("paused"); s.HomeGatewayHeadsUp = {type: "object", properties: {}}'
accepts added-optional "HomeGatewaySession.pinned, HomeGatewaySessionState: member paused, HomeGatewayHeadsUp"

edit raised-version 'delete s.HomeGatewaySession.properties.title; s.HomeGatewaySession.required = s.HomeGatewaySession.required.filter(f => f !== "title")'
api=10 accepts raised-version "HOME_GATEWAY_API_VERSION rose from 9 to 10"
api=10 accepts raised-version "HomeGatewaySession.title: removed or renamed"

status=0
"$check" "$base" "$work/raised-version.json" 9 10 5 5 >"$work/out.txt" 2>"$work/err.txt" || status=$?
[ "$status" = 1 ] || fail "unchanged-oldest: exit $status, want 1; stderr: $(cat "$work/err.txt")"
grep -qF -- "HOME_GATEWAY_OLDEST_API_VERSION stayed at 5" "$work/err.txt" || fail "unchanged-oldest: missing message: $(cat "$work/err.txt")"

"$check" "$base" "$work/raised-version.json" 9 10 5 10 >"$work/out.txt" 2>"$work/err.txt" || fail "raised-oldest: refused: $(cat "$work/err.txt")"
grep -qF -- "HOME_GATEWAY_API_VERSION rose from 9 to 10" "$work/out.txt" || fail "raised-oldest: missing message: $(cat "$work/out.txt")"

HOME_GATEWAY_COMPAT_BASE=HEAD "$check" >"$work/out.txt" 2>"$work/err.txt" || fail "custom-base: refused: $(cat "$work/err.txt")"
grep -qF -- "HEAD:internal/protocol/homegateway/schema.json" "$work/out.txt" || fail "custom-base: did not use HOME_GATEWAY_COMPAT_BASE: $(cat "$work/out.txt")"

cat <<'EOF' >"$work/expired.tsp"
model HomeGatewayOld {
  #deprecated "old phones only, until api 9; use new_field"
  legacy?: string;
}
EOF
status=0
HOME_GATEWAY_SCHEMA_TSP="$work/expired.tsp" "$check" "$base" "$work/unchanged.json" 10 10 9 10 >"$work/out.txt" 2>"$work/err.txt" || status=$?
[ "$status" = 1 ] || fail "expired-deprecated: exit $status, want 1; stderr: $(cat "$work/err.txt")"
grep -qF -- "HomeGatewayOld.legacy (until api 9" "$work/err.txt" || fail "expired-deprecated: missing target: $(cat "$work/err.txt")"

cat <<'EOF' >"$work/bad-note.tsp"
#deprecated "old thing"
model HomeGatewayBad {
  x: string;
}
EOF
status=0
HOME_GATEWAY_SCHEMA_TSP="$work/bad-note.tsp" "$check" "$base" "$work/unchanged.json" 10 10 9 10 >"$work/out.txt" 2>"$work/err.txt" || status=$?
[ "$status" = 1 ] || fail "bad-deprecated-note: exit $status, want 1; stderr: $(cat "$work/err.txt")"
grep -qF -- 'must match "old phones only, until api <N>' "$work/err.txt" || fail "bad-deprecated-note: missing rule: $(cat "$work/err.txt")"

echo "check-home-gateway-compat: all cases passed"
