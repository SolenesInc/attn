#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

output_mode="text"
field="fingerprint"
app=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --json)
      output_mode="json"
      shift
      ;;
    --field)
      field="${2:-}"
      if [[ -z "${field}" ]]; then
        echo "--field requires a value" >&2
        exit 1
      fi
      shift 2
      ;;
    --app)
      app="${2:-}"
      if [[ "${app}" != native ]]; then
        echo "--app must be native, got: ${app}" >&2
        exit 1
      fi
      shift 2
      ;;
    --help|-h)
      cat <<'EOF'
Usage:
  scripts/source-fingerprint.sh
  scripts/source-fingerprint.sh --field fingerprint
  scripts/source-fingerprint.sh --json
  scripts/source-fingerprint.sh --app native --field fingerprint

Without --app, the fingerprint covers the sources the daemon, CLI and PTY host
build from. --app native also covers native/, the app's source.

Fields:
  fingerprint
  commit
  short_commit
  dirty
  dirty_paths_base64
EOF
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

hash_file() {
  local path="$1"
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$path" | awk '{print $1}'
    return
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$path" | awk '{print $1}'
    return
  fi
  if command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$path" | awk '{print $NF}'
    return
  fi
  echo "No SHA-256 implementation found (tried shasum, sha256sum, openssl)" >&2
  exit 1
}

should_exclude_path() {
  local relative_path="$1"
  # Only app + daemon source is tracked, and the guide pages the daemon binary
  # embeds. Everything else — other docs, tests, the scenario harness under app/,
  # scripts, maintainer skills, Blood tools and CI config — can change without
  # invalidating the packaged app bundle, so skipping those paths keeps
  # iteration fast. native/ counts only for the native app's build.
  case "${relative_path}" in
    native/*) [[ "${app}" == native ]] && return 1 || return 0 ;;
    internal/prompts/content/*) return 1 ;;
    cmd/prompt-editor/*|internal/prompts/scenarios/*|.prompt-editor/*) return 0 ;;
    scripts/build-app-instance.sh) return 1 ;;
    app/*)                          return 0 ;;
    docs/guide/*.go|docs/guide/tutorials/*|docs/guide/reference/*|docs/guide/diagrams/*.txt) return 1 ;;
    docs/*)                         return 0 ;;
    scripts/*)                      return 0 ;;
    .agents/*|blood/*)              return 0 ;;
    .github/*)                      return 0 ;;
    *.md)                           return 0 ;;
    *.test.ts|*.test.tsx|*.test.js|*.test.mjs|*.test.jsx) return 0 ;;
    *.spec.ts|*.spec.tsx|*.spec.js|*.spec.mjs)            return 0 ;;
    *_test.go)                      return 0 ;;
  esac
  return 1
}

emit_result() {
  local fingerprint="$1"
  local commit="$2"
  local short_commit="$3"
  local dirty="$4"
  local dirty_paths_base64="$5"

  if [[ "${output_mode}" == "json" ]]; then
    printf '{"fingerprint":"%s","commit":"%s","short_commit":"%s","dirty":%s,"dirty_paths_base64":"%s"}\n' \
      "${fingerprint}" "${commit}" "${short_commit}" "${dirty}" "${dirty_paths_base64}"
    return
  fi

  case "${field}" in
    fingerprint)
      printf '%s\n' "${fingerprint}"
      ;;
    commit)
      printf '%s\n' "${commit}"
      ;;
    short_commit)
      printf '%s\n' "${short_commit}"
      ;;
    dirty)
      printf '%s\n' "${dirty}"
      ;;
    dirty_paths_base64)
      printf '%s\n' "${dirty_paths_base64}"
      ;;
    *)
      echo "Unknown field: ${field}" >&2
      exit 1
      ;;
  esac
}

selected_paths() {
  local relative_path
  while IFS= read -r -d '' relative_path; do
    if ! should_exclude_path "${relative_path}"; then
      printf '%s\0' "${relative_path}"
    fi
  done
}

write_payload_with_perl() {
  perl -e '
    chdir shift or die "chdir: $!\n";
    binmode STDIN;
    binmode STDOUT;
    $/ = "\0";
    while (defined(my $path = <STDIN>)) {
      chomp $path;
      print $path, "\0";
      if (-l $path) {
        defined(my $target = readlink $path) or die "readlink $path: $!\n";
        $target =~ s/\n+\z//;
        print "__SYMLINK__", $target;
      } elsif (-f $path) {
        open(my $file, "<:raw", $path) or die "open $path: $!\n";
        local $/ = \1048576;
        while (defined(my $chunk = <$file>)) { print $chunk }
        close $file or die "read $path: $!\n";
      } else {
        print "__MISSING__";
      }
      print "\0";
    }
    close STDOUT or die "write: $!\n";
  ' "${ROOT_DIR}"
}

write_payload_with_cat() {
  local relative_path absolute_path
  while IFS= read -r -d '' relative_path; do
    absolute_path="${ROOT_DIR}/${relative_path}"
    printf '%s\0' "${relative_path}"
    if [[ -L "${absolute_path}" ]]; then
      printf '__SYMLINK__%s' "$(readlink "${absolute_path}")"
    elif [[ -f "${absolute_path}" ]]; then
      cat "${absolute_path}"
    else
      printf '__MISSING__'
    fi
    printf '\0'
  done
}

write_payload() {
  if command -v perl >/dev/null 2>&1; then
    write_payload_with_perl
  else
    write_payload_with_cat
  fi
}

if ! git -C "${ROOT_DIR}" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  emit_result "unknown" "unknown" "unknown" "false" ""
  exit 0
fi

commit="$(git -C "${ROOT_DIR}" rev-parse HEAD 2>/dev/null || printf 'unknown')"
short_commit="$(git -C "${ROOT_DIR}" rev-parse --short=12 HEAD 2>/dev/null || printf 'unknown')"

if [[ "${output_mode}" == "text" && ( "${field}" == "commit" || "${field}" == "short_commit" ) ]]; then
  emit_result "" "${commit}" "${short_commit}" "" ""
  exit 0
fi

dirty_paths_base64="$({
  git -C "${ROOT_DIR}" diff --name-only -z --ignore-submodules --
  git -C "${ROOT_DIR}" diff --cached --name-only -z --ignore-submodules --
  git -C "${ROOT_DIR}" ls-files --others --exclude-standard -z
} | sort -zu | selected_paths | base64 | tr -d '\n')"

dirty="false"
if [[ -n "${dirty_paths_base64}" ]]; then
  dirty="true"
fi

if [[ "${output_mode}" == "text" && "${field}" != "fingerprint" ]]; then
  emit_result "" "${commit}" "${short_commit}" "${dirty}" "${dirty_paths_base64}"
  exit 0
fi

if [[ "${dirty}" == "false" ]]; then
  emit_result "git:${commit}" "${commit}" "${short_commit}" "${dirty}" "${dirty_paths_base64}"
  exit 0
fi

tmp_payload="$(mktemp "${TMPDIR:-/tmp}/attn-source-fingerprint.XXXXXX")"
cleanup() {
  rm -f "${tmp_payload}"
}
trap cleanup EXIT

git -C "${ROOT_DIR}" ls-files -z --cached --others --exclude-standard |
  selected_paths |
  write_payload >"${tmp_payload}"

tree_hash="$(hash_file "${tmp_payload}")"
emit_result "tree:${tree_hash}" "${commit}" "${short_commit}" "${dirty}" "${dirty_paths_base64}"
