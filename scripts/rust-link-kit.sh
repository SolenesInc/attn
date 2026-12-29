#!/usr/bin/env bash
set -euo pipefail

kit="${ATTN_LINK_KIT_DIR:?ATTN_LINK_KIT_DIR is required}"
cp_cmd=(cp)
[ "$(uname -s)" = Linux ] && cp_cmd=(cp --reflink=auto)

expanded=()
expand_args() {
  local arg line
  for arg in "$@"; do
    if [[ "$arg" == @* && -f "${arg#@}" ]]; then
      while IFS= read -r line || [[ -n "$line" ]]; do
        [[ -n "$line" ]] || continue
        if [[ "$line" == \"*\" ]]; then
          line="${line#\"}"
          line="${line%\"}"
          line="${line//\\\"/\"}"
          line="${line//\\\\/\\}"
        fi
        expanded+=("$line")
      done < "${arg#@}"
    else
      expanded+=("$arg")
    fi
  done
}
expand_args "$@"

out=""
lib_dirs=()
for ((i = 0; i < ${#expanded[@]}; i++)); do
  case "${expanded[$i]}" in
    -o)
      if [[ $((i + 1)) -lt ${#expanded[@]} ]]; then
        out="${expanded[$((i + 1))]}"
        i=$((i + 1))
      fi
      ;;
    -L)
      if [[ $((i + 1)) -lt ${#expanded[@]} ]]; then
        lib_dirs+=("${expanded[$((i + 1))]}")
        i=$((i + 1))
      fi
      ;;
    -L*)
      lib_dirs+=("${expanded[$i]#-L}")
      ;;
  esac
done
[[ -n "$out" ]] || { echo "rust-link-kit: missing -o argument" >&2; exit 1; }

find_static_lib() {
  local name="$1" dir
  for dir in ${lib_dirs[@]+"${lib_dirs[@]}"}; do
    if [[ -f "$dir/lib${name}.a" ]]; then
      printf '%s' "$dir/lib${name}.a"
      return 0
    fi
  done
  return 1
}

copied=""
copy_input() {
  local src="$1"
  n=$((n + 1))
  copied="$n-$(basename "$src")"
  "${cp_cmd[@]}" "$src" "$kit/in/$copied"
}

rewritten_filelist=""
rewrite_filelist() {
  local src="$1" line
  n=$((n + 1))
  rewritten_filelist="$n-filelist"
  local dest="$kit/in/$rewritten_filelist"
  : > "$dest"
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ -n "$line" ]] || continue
    [[ -f "$line" ]] || { echo "rust-link-kit: filelist entry missing: $line" >&2; exit 1; }
    copy_input "$line"
    printf '%s\n' "$copied" >> "$dest"
  done < "$src"
}

rm -rf "$kit"
mkdir -p "$kit/in"
: > "$kit/args"
n=0
i=0
while [[ $i -lt ${#expanded[@]} ]]; do
  arg="${expanded[$i]}"
  case "$arg" in
    -o | -L)
      i=$((i + 2))
      continue
      ;;
    -L*)
      i=$((i + 1))
      continue
      ;;
    -filelist)
      rewrite_filelist "${expanded[$((i + 1))]}"
      printf 'FILELIST/%s\n' "$rewritten_filelist" >> "$kit/args"
      i=$((i + 2))
      continue
      ;;
    -Wl,-filelist,*)
      rewrite_filelist "${arg#-Wl,-filelist,}"
      printf 'FILELIST/%s\n' "$rewritten_filelist" >> "$kit/args"
      i=$((i + 1))
      continue
      ;;
    -exported_symbols_list | -order_file)
      copy_input "${expanded[$((i + 1))]}"
      printf 'WL_FILE/%s/%s\n' "$arg" "$copied" >> "$kit/args"
      i=$((i + 2))
      continue
      ;;
    -l)
      if [[ $((i + 1)) -lt ${#expanded[@]} ]]; then
        if lib_path="$(find_static_lib "${expanded[$((i + 1))]}")"; then
          copy_input "$lib_path"
          printf 'IN/%s\n' "$copied" >> "$kit/args"
        else
          printf '%s\n%s\n' "$arg" "${expanded[$((i + 1))]}" >> "$kit/args"
        fi
        i=$((i + 2))
        continue
      fi
      ;;
    -l*)
      if lib_path="$(find_static_lib "${arg#-l}")"; then
        copy_input "$lib_path"
        printf 'IN/%s\n' "$copied" >> "$kit/args"
        i=$((i + 1))
        continue
      fi
      ;;
    -Wl,-exported_symbols_list,* | -Wl,-order_file,*)
      rest="${arg#-Wl,}"
      flag="${rest%%,*}"
      copy_input "${rest#*,}"
      printf 'WL_FILE/%s/%s\n' "$flag" "$copied" >> "$kit/args"
      i=$((i + 1))
      continue
      ;;
  esac
  if [[ -f "$arg" ]]; then
    copy_input "$arg"
    printf 'IN/%s\n' "$copied" >> "$kit/args"
  else
    printf '%s\n' "$arg" >> "$kit/args"
  fi
  i=$((i + 1))
done

mkdir -p "$(dirname "$out")"
printf '#!/bin/sh\nexit 0\n' > "$out"
chmod 755 "$out"
