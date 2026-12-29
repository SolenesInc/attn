#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bundle="$root/scripts/linux-bundle.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-linux-bundle-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin" "$work/uploads"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$*" == *'/actions/runs/42/artifacts?'* ]]; then
  jq -r "${!#}" "$FAKE_UPLOADS/list.json"
elif [[ "$2" =~ /actions/artifacts/([0-9]+)/zip$ ]]; then
  cat "$FAKE_UPLOADS/${BASH_REMATCH[1]}.zip"
else
  echo "unexpected gh command: $*" >&2
  exit 2
fi
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" GITHUB_REPOSITORY=example/attn FAKE_UPLOADS="$work/uploads" RUNNER_TEMP="$work"
export ATTN_RUST_ATTND_PROFILE=public ATTN_RUST_CLI_PROFILE=public
commit=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
other=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb

# preflight <dir> <commit> <source fingerprint> <attempt> [<attnd profile>] [<cli profile>]
preflight() {
  local dir="$work/$1"
  mkdir "$dir"
  printf '#!/usr/bin/env bash\necho %s\n' "'{\"gitCommit\":\"$2\",\"sourceFingerprint\":\"$3\"}'" >"$dir/attnd-linux-amd64"
  printf 'attn of %s\n' "$1" >"$dir/attn-linux-amd64"
  printf 'attn-pty-host of %s\n' "$1" >"$dir/attn-pty-host-linux-amd64"
  chmod +x "$dir/attnd-linux-amd64"
  ATTN_RUST_ATTND_PROFILE="${5:-public}" ATTN_RUST_CLI_PROFILE="${6:-public}" GITHUB_RUN_ID=42 GITHUB_RUN_ATTEMPT="$4" "$bundle" describe amd64 "$dir" >/dev/null
}
# upload <id> <dir>: what upload-artifact and the artifact download make of the folder, which drops the file modes
upload() { (cd "$work/$2" && chmod 644 ./* && zip -q "$FAKE_UPLOADS/$1.zip" -- *); }
# offer <attempt>:<id>:<expired>...
offer() {
  local entry list='[{"name": "release-linux-arm64-attempt-1", "id": 99, "expired": false}, {"name": "test-receipts", "id": 98, "expired": false}]'
  for entry in "$@"; do
    list="$(jq -c --arg entry "$entry" '($entry | split(":")) as $e | . + [{name: ("release-linux-amd64-attempt-" + $e[0]), id: ($e[1] | tonumber), expired: ($e[2] == "true")}]' <<<"$list")"
  done
  jq -n --argjson list "$list" '{artifacts: $list}' >"$FAKE_UPLOADS/list.json"
}
expect_taken() {
  local accepted="$1" from="$2"
  rm -rf "$work/taken"
  "$bundle" take amd64 "$work/taken" "$commit" 42 "$accepted" >"$work/taken.out" 2>&1 || { cat "$work/taken.out" >&2; exit 1; }
  grep -qx "attn of $from" "$work/taken/attn-linux-amd64" || { echo "attempt $accepted took other programs than those of $from" >&2; exit 1; }
  [[ -x "$work/taken/attnd-linux-amd64" ]] || { echo 'a taken program cannot be started' >&2; exit 1; }
}
expect_refused() {
  local accepted="$1" reason="$2"
  rm -rf "$work/refused"
  if "$bundle" take amd64 "$work/refused" "$commit" 42 "$accepted" >"$work/refused.out" 2>&1; then
    echo "a release took a bundle although: $reason" >&2
    exit 1
  fi
  grep -qF "$reason" "$work/refused.out" || { echo "the refusal does not say '$reason':" >&2; cat "$work/refused.out" >&2; exit 1; }
  [[ ! -e "$work/refused" ]] || { echo "a refused bundle left programs behind: $reason" >&2; exit 1; }
}

preflight first "$commit" "git:$commit" 1
preflight second "$commit" "git:$commit" 2
preflight tenth "$commit" "git:$commit" 10
upload 1 first
upload 2 second
upload 10 tenth
offer 10:10:false 2:2:false 1:1:false
expect_taken 1 first
expect_taken 2 second
expect_taken 9 second
expect_taken 10 tenth
offer 2:2:false
expect_refused 1 'uploaded none up to attempt 1'
offer
expect_refused 1 'uploaded none up to attempt 1'
offer 1:1:false 2:2:true
expect_refused 2 'attempt 2, has expired'

preflight wrong-commit "$other" "git:$other" 1
upload 3 wrong-commit
offer 1:3:false
expect_refused 1 "its commit is $other"

preflight changed-tree "$commit" tree:0123 1
upload 4 changed-tree
offer 1:4:false
expect_refused 1 'its source is tree:0123'

preflight other-settings "$commit" "git:$commit" 1 release
upload 5 other-settings
offer 1:5:false
expect_refused 1 'its build key of attnd is'

preflight other-cli-settings "$commit" "git:$commit" 1 public release
upload 9 other-cli-settings
offer 1:9:false
expect_refused 1 'its build key of attn is'

cp -r "$work/first" "$work/other-attempt"
upload 6 other-attempt
offer 2:6:false
expect_refused 2 'its attempt is 1'

cp -r "$work/first" "$work/changed-program"
printf 'more\n' >>"$work/changed-program/attn-pty-host-linux-amd64"
upload 7 changed-program
offer 1:7:false
expect_refused 1 'its programs do not match its checksums'

head -c 300 "$FAKE_UPLOADS/1.zip" >"$FAKE_UPLOADS/8.zip"
offer 1:8:false
expect_refused 1 'its archive is damaged'

echo 'linux bundle: OK'
