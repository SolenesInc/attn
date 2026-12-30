#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="$root/scripts/publish-release.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-publish-release-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$FAKE_GH_LOG"

if [[ "$1 $2" == "release view" ]]; then
  exit 0
fi
if [[ "$1 $2 $3 $4" == "api repos/example/attn/releases --paginate --jq" ]]; then
  jq -r "$5" <<'JSON'
[
  {"id": 1230, "tag_name": "v1.2.4-nightly.20261230.2", "draft": true},
  {"id": 129, "tag_name": "v1.2.9", "draft": true},
  {"id": 1210, "tag_name": "v1.2.10", "draft": true},
  {"id": 125, "tag_name": "v1.2.5", "draft": true},
  {"id": 124, "tag_name": "v1.2.4", "draft": true},
  {"id": 123, "tag_name": "v1.2.3", "draft": false}
]
JSON
  exit 0
fi
if [[ "$1 $2" == api\ repos/example/attn/git/matching-refs/tags/* ]]; then
  jq -r "$4" "$FAKE_TAGS"
  exit 0
fi
if [[ "$1 $2 $3 $4" == "api --method POST repos/example/attn/git/refs" ]]; then
  exit 0
fi
if [[ "$1 $2" == "api --method" && "$3" == "PATCH" && "$4" == repos/*/releases/* ]]; then
  case "${4##*/}" in
    1230) tag=v1.2.4-nightly.20261230.2 ;;
    124) tag=v1.2.4 ;;
    125) tag=v1.2.5 ;;
    129) tag=v1.2.9 ;;
    1210) tag=v1.2.10 ;;
    *) echo "unexpected release id: ${4##*/}" >&2; exit 2 ;;
  esac
  [[ "$*" == *'-F draft=false'* ]]
  [[ "$*" == *'-f make_latest=legacy'* ]]

  if [[ "$tag" == "v1.2.4" && -p "$FAKE_OLDER_STARTED" ]]; then
    printf 'started\n' >"$FAKE_OLDER_STARTED"
    read -r _ <"$FAKE_OLDER_CONTINUE"
  fi

  touch "$FAKE_RELEASE_STATE/$tag"
  latest="$(
    for release_path in "$FAKE_RELEASE_STATE"/*; do
      [[ -f "$release_path" ]] || continue
      basename "$release_path"
    done | sort -V | tail -n 1
  )"
  printf '%s\n' "$latest" >"$FAKE_LATEST_TAG"
  exit 0
fi
echo "unexpected gh command: $*" >&2
exit 2
EOF
chmod +x "$work/bin/gh"

export PATH="$work/bin:$PATH"
export GITHUB_REPOSITORY=example/attn
export FAKE_GH_LOG="$work/gh.log"
export FAKE_RELEASE_STATE="$work/releases"
export FAKE_LATEST_TAG="$work/latest"
export FAKE_OLDER_STARTED="$work/older-started"
export FAKE_OLDER_CONTINUE="$work/older-continue"
export FAKE_TAGS="$work/tags.json"
sha=1111111111111111111111111111111111111111
other_sha=2222222222222222222222222222222222222222
mkdir -p "$FAKE_RELEASE_STATE"
printf '[{"ref":"refs/tags/v1.2.90","object":{"sha":"%s"}}]' "$other_sha" >"$FAKE_TAGS"

"$script" v1.2.9 "$sha" >"$work/numeric-older.out"
"$script" v1.2.10 "$sha" >"$work/numeric-newer.out"
[[ "$(<"$FAKE_LATEST_TAG")" == "v1.2.10" ]]

rm -f "$FAKE_RELEASE_STATE"/*
mkfifo "$FAKE_OLDER_STARTED" "$FAKE_OLDER_CONTINUE"

: >"$FAKE_GH_LOG"
"$script" v1.2.4 "$sha" >"$work/older.out" &
older_pid=$!
read -r _ <"$FAKE_OLDER_STARTED"
"$script" v1.2.5 "$sha" >"$work/newer.out"
printf 'continue\n' >"$FAKE_OLDER_CONTINUE"
wait "$older_pid"
[[ "$(<"$FAKE_LATEST_TAG")" == "v1.2.5" ]]
grep -Fq 'api --method PATCH repos/example/attn/releases/124 -F draft=false -f make_latest=legacy' "$FAKE_GH_LOG"
grep -Fq 'api --method PATCH repos/example/attn/releases/125 -F draft=false -f make_latest=legacy' "$FAKE_GH_LOG"

"$script" v1.2.4-nightly.20261230.2 "$sha" >"$work/nightly.out"
grep -Fq 'api --method PATCH repos/example/attn/releases/1230 -F draft=false -f make_latest=legacy' "$FAKE_GH_LOG"

if "$script" unsafe-tag "$sha" >"$work/invalid.out" 2>&1; then
  echo "invalid release tag was published" >&2
  exit 1
fi

grep -Fq "api --method POST repos/example/attn/git/refs -f ref=refs/tags/v1.2.5 -f sha=$sha" "$FAKE_GH_LOG"

: >"$FAKE_GH_LOG"
printf '[{"ref":"refs/tags/v1.2.9","object":{"sha":"%s"}}]' "$sha" >"$FAKE_TAGS"
"$script" v1.2.9 "$sha" >"$work/tagged.out"
grep -Fq 'releases/129 -F draft=false' "$FAKE_GH_LOG"
if grep -Fq 'git/refs -f' "$FAKE_GH_LOG"; then
  echo "publishing again created the tag again" >&2
  exit 1
fi

: >"$FAKE_GH_LOG"
if "$script" v1.2.9 "$other_sha" >"$work/moved.out" 2>&1 || grep -Fq 'method P' "$FAKE_GH_LOG"; then
  echo "a tag of another commit was published" >&2
  exit 1
fi

echo "publish release: OK"
