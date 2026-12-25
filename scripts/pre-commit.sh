#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

go_files=()
pty_host_rust_files=()
cli_rust_files=()
native_rust_files=()
linked_rust_files=()
while IFS= read -r -d '' file; do
  case "$file" in
    *.go) go_files+=("$file") ;;
    pty-host/*.rs) pty_host_rust_files+=("$file") ;;
    cli/protocol/src/generated.rs | cli/protocol/src/go_values.rs | cli/protocol/src/placements.rs | cli/attn/src/commands/*/help_generated.rs | rust/attn-foundation/src/*/generated.rs | rust/attn-transcript/src/prompts/hints/generated.rs) continue ;;
    cli/*.rs) cli_rust_files+=("$file") ;;
    native/*.rs) native_rust_files+=("$file") ;;
    rust/*.rs) linked_rust_files+=("$file") ;;
    *) continue ;;
  esac
  if ! git diff --quiet -- "$file"; then
    printf 'Cannot auto-format partially staged file: %s\n' "$file" >&2
    exit 1
  fi
done < <(git diff --cached --name-only -z --diff-filter=ACMR)

format_rust() {
  local edition="$1"
  shift
  rustfmt --edition "$edition" --config skip_children=true "$@"
  git add -- "$@"
}

if [ "${#go_files[@]}" -gt 0 ]; then
  gofmt -w "${go_files[@]}"
  git add -- "${go_files[@]}"
fi

if [ "${#pty_host_rust_files[@]}" -gt 0 ]; then
  format_rust 2024 "${pty_host_rust_files[@]}"
fi

if [ "${#cli_rust_files[@]}" -gt 0 ]; then
  format_rust 2024 "${cli_rust_files[@]}"
fi

if [ "${#linked_rust_files[@]}" -gt 0 ]; then
  format_rust 2024 "${linked_rust_files[@]}"
fi

if [ "${#native_rust_files[@]}" -gt 0 ]; then
  (cd native && rustfmt --edition 2024 --config skip_children=true "${native_rust_files[@]#native/}")
  git add -- "${native_rust_files[@]}"
fi
