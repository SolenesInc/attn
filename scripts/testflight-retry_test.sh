#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="$root/mobile/app/scripts/testflight-retry.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-testflight-retry-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
filter=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  [ "${args[$i]}" != --jq ] || filter="${args[$((i + 1))]}"
done
case "$1 $2" in
  "run view") jq -n --argjson run "$3" '{jobs: [{name: "Decide whether to upload", databaseId: 1}, {name: "Upload to TestFlight", databaseId: ($run * 10)}]}' | jq -r "$filter" ;;
  "api repos/{owner}/{repo}/check-runs/1000/annotations")
    jq -n --arg why "$FAKE_WHY" '[{annotation_level: "failure", message: $why}, {annotation_level: "notice", message: "Jobs may queue longer."}]' | jq -r "$filter" ;;
  "run list") jq -r "$filter" <<<"$FAKE_RUNS" ;;
  "workflow run") echo "$*" >>"$FAKE_STARTED" ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
EOF
chmod +x "$work/bin/gh"

expect() {
  local name="$1" try="$2" why="$3" runs="$4" want_started="$5" want_out="$6" out
  : >"$work/started"
  out="$(FAKE_WHY="$why" FAKE_RUNS="$runs" FAKE_STARTED="$work/started" GITHUB_RUN_ID=100 TRY="$try" \
    PATH="$work/bin:$PATH" "$script" 2>"$work/err")" || { echo "FAIL $name: $(cat "$work/err")" >&2; exit 1; }
  if [ "$(cat "$work/started")" != "$want_started" ] || [[ "$out" != $want_out ]]; then
    echo "FAIL $name: started '$(cat "$work/started")', output '$out'; want '$want_started', '$want_out'" >&2
    exit 1
  fi
}

dropped='The job was not acquired by Runner of type hosted even after multiple attempts'
alone='[{"databaseId":100,"status":"in_progress"},{"databaseId":99,"status":"queued"}]'

expect "a dropped build starts again" 1 "$dropped" "$alone" 'workflow run testflight.yml --ref main -f try=2' ''
expect "a second drop counts on" 2 "$dropped" "$alone" 'workflow run testflight.yml --ref main -f try=3' ''
expect "a build that ran out of time alerts at once" 1 'The job has exceeded the maximum execution time of 6h0m0s' "$alone" '' 'gave_up=*maximum execution time*gh workflow run testflight.yml'
expect "a finished newer run does not stop a retry" 1 "$dropped" \
  '[{"databaseId":101,"status":"completed"},{"databaseId":100,"status":"in_progress"}]' 'workflow run testflight.yml --ref main -f try=2' ''
expect "a newer run replaces the retry" 1 "$dropped" \
  '[{"databaseId":101,"status":"queued"},{"databaseId":100,"status":"in_progress"}]' '' ''
expect "a replaced build stays replaced" 1 'Canceling since a higher priority waiting request for testflight exists' "$alone" '' ''
expect "a build a person cancelled stays cancelled" 1 'The run was canceled by @someone. The operation was canceled.' "$alone" '' ''
expect "the last try gives up with a reason" 20 "$dropped" "$alone" '' "gave_up=*$dropped*gh workflow run testflight.yml"

echo "testflight-retry tests passed"
