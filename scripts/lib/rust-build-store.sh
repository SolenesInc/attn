#!/usr/bin/env bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/libghostty-vt.sh"
source "$(dirname "${BASH_SOURCE[0]}")/lock-fd.sh"
source "$(dirname "${BASH_SOURCE[0]}")/machine-cargo.sh"
source "$(dirname "${BASH_SOURCE[0]}")/rust-build-turn.sh"

readonly usage="usage: rust-build-store.sh provide <recipe> [--target TRIPLE]
       rust-build-store.sh provide-in-worktree <recipe> [--target TRIPLE]
       rust-build-store.sh provide-variants <list-file>
       rust-build-store.sh key <recipe> [--target TRIPLE]
       rust-build-store.sh entry <recipe> [--target TRIPLE]
       rust-build-store.sh ensure-toolchain <recipe>
       rust-build-store.sh build-env <recipe> [--target TRIPLE]
recipes: attn attn-pty-host attn-app attn-module-check attnd-linked rust-attnd"
readonly idle_minutes=$((7 * 24 * 60))
repo="$vt_repo_dir"
store="$(dirname "$(vt_cache_root)")/rust-builds"
readonly store
# What Cargo keeps for old versions never goes by itself. One build, 2026-12-26 and -25: debug 7.4 GB, release 11 GB
# with two targets. After a day of versions release held 23 GB on Linux and 31 GB on a Mac.
readonly shared_debug_limit_gb=16
readonly shared_release_limit_gb=24
# A stored attnd was last asked for at most 6.8 hours after its build, 99% of them within 1.1. The busiest 6.8
# hours made 37 GB of them, the busiest 24 hours 69 (ai-sandbox, 2026-12-27).
# A Mac has less disk to give. Its busiest 6.8 hours made 15 GB, and the store held 39 GB there that day.
readonly stored_attnds_limit_gb=$([ "$(uname -s)" = Darwin ] && echo 20 || echo 60)
# The crates of a release build without its incremental state.
readonly shared_public_limit_gb=$shared_release_limit_gb
# A debug build of attnd from nothing takes about 9.5 GB of memory (2026-12-26).
readonly debug_build_memory_gb=10

die() {
  echo "error: $*" >&2
  exit 1
}

export MBX_INCREMENTAL=1 MBX_SHARE_OUT_DIR=0 MBX_SHARE_WORKSPACE_ROOT=0

host_triple() {
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) printf 'aarch64-apple-darwin' ;;
    Linux-x86_64) printf 'x86_64-unknown-linux-gnu' ;;
    Linux-aarch64) printf 'aarch64-unknown-linux-gnu' ;;
    *) die "no Rust triple known for host $(uname -s)-$(uname -m)" ;;
  esac
}

zig_link_target() {
  case "$1" in
    x86_64-unknown-linux-gnu) printf 'x86_64-linux-gnu.2.28' ;;
    aarch64-unknown-linux-gnu) printf 'aarch64-linux-gnu.2.28' ;;
    *) die "cannot cross-build for '$1': --target takes x86_64-unknown-linux-gnu or aarch64-unknown-linux-gnu" ;;
  esac
}

vt_platform() {
  case "$triple" in
    aarch64-apple-darwin) printf 'darwin_arm64' ;;
    x86_64-unknown-linux-gnu) printf 'linux_amd64' ;;
    aarch64-unknown-linux-gnu) printf 'linux_arm64' ;;
  esac
}

load_recipe() {
  recipe="$1"
  declared=()
  tests_too=()
  target_dir=""
  depinfo=""
  local vt="third_party/ghostty-vt/$(vt_platform)"
  local app_workspace=(native/{Cargo.toml,Cargo.lock,clippy.toml,.cargo,crates} native/cli/protocol)
  case "$recipe" in
    attn)
      workspace=cli binary=attn profile=release
      cargo_args=(--release)
      case "${ATTN_RUST_CLI_PROFILE:-release}" in
        release) ;;
        debug) profile=debug cargo_args=() ;;
        *) die "ATTN_RUST_CLI_PROFILE is '$ATTN_RUST_CLI_PROFILE'; it takes release or debug" ;;
      esac
      roots=(cli)
      ;;
    attn-pty-host)
      workspace=pty-host binary=attn-pty-host profile=release
      cargo_args=(--release)
      roots=(pty-host ghostty-vt.pin "$vt/lib" "$vt/include")
      declared=("ATTN_PTY_HOST_SNAPSHOT_FORMAT=$(bash "$repo/scripts/snapshot-format.sh")")
      ;;
    attn-pty-host-variant)
      workspace=pty-host binary=attn-pty-host profile=debug
      cargo_args=()
      [[ -z "$variant_fault" ]] || cargo_args=(--features adopt-fault)
      target_dir="$repo/pty-host/target/test-variants/$variant_name"
      roots=(pty-host ghostty-vt.pin "$vt/lib" "$vt/include")
      declared=("ATTN_PTY_HOST_SNAPSHOT_FORMAT=$variant_format")
      ;;
    attn-app)
      workspace=native binary=attn-app profile=debug
      cargo_args=(-p attn-app)
      roots=("${app_workspace[@]}" native/rust/Cargo.toml native/rust/attn-{livedoc,markdown}/{Cargo.toml,src} native/rust/attn-stamp internal/modules/builtin internal/chromium/engine.lock
        internal/colors/schemes ghostty-vt-native.lock ghostty-vt-wasm.lock scripts/snapshot-format.sh "$vt/lib" "$vt/include")
      ;;
    attn-module-check)
      workspace=native binary=attn-module-check profile=debug
      cargo_args=(-p attn-tile --bin attn-module-check)
      roots=("${app_workspace[@]}" internal/modules/builtin internal/colors/schemes)
      ;;
    attnd-linked)
      workspace=rust/attnd-linked binary=libattnd_linked.a depinfo=libattnd_linked.d profile=release
      cargo_args=(--release)
      roots=(rust/attnd-linked)
      # rustc 1.100's own target for aarch64-apple-darwin; without it cc builds C for the SDK's 26.2 and ld warns against Go's 26.0.
      [[ "$triple" != *-apple-darwin ]] || declared=("MACOSX_DEPLOYMENT_TARGET=11.0")
      ;;
    rust-attnd)
      workspace=rust binary=attnd profile=release
      cargo_args=(--release -p attnd)
      case "${ATTN_RUST_ATTND_PROFILE:-release}" in
        release) ;;
        public) profile=public cargo_args=(--profile public -p attnd) ;;
        debug) profile=debug cargo_args=(-p attnd) ;;
        *) die "ATTN_RUST_ATTND_PROFILE is '$ATTN_RUST_ATTND_PROFILE'; it takes release, public or debug" ;;
      esac
      roots=(rust/Cargo.toml rust/Cargo.lock rust/clippy.toml rust/.cargo rust/cli/Cargo.toml rust/cli/attn rust/cli/protocol internal/store internal/colors/schemes
        internal/attnskill/retired_attn_skill_blobs.txt internal/chatlog/migrations internal/prompts docs/guide internal/catalog/content
        internal/modules/{attn.d.luau,builtin,guide.md,luau.md,programs.md,surface.md} internal/surface/{guide.md,reference.md}
        internal/daemon/agent_tools_generated.json internal/daemon/artifact_page internal/claudemod/mod internal/harness/internal/acp/pi internal/harness/internal/marks internal/harness/internal/opencode/observer internal/script/prelude.js
        cmd/attn-notebook-sync go.mod go.sum scripts/build-notebook-sync.sh)
      while IFS= read -r crate; do roots+=("$crate"); done < <(cd "$repo" && compgen -G 'rust/attn*' | grep -vx rust/attn-testworld)
      declared=("ATTN_PTY_HOST_SNAPSHOT_FORMAT=$(bash "$repo/scripts/snapshot-format.sh")")
      ;;
    *) die "unknown recipe '$recipe'"$'\n'"$usage" ;;
  esac
  target_dir="${target_dir:-$repo/$workspace/target}"
}

input_sums() {
  local root present=()
  for root in "$@"; do [[ ! -e "$root" ]] || present+=("$root"); done
  [[ ${#present[@]} -gt 0 ]] || return 0
  local -a sum
  read -ra sum <<<"$(sha256_command)"
  find -L "${present[@]}" \( -path "$workspace/target" -o -path rust/attnd-linked/target \) -prune -o -type f -print0 |
    LC_ALL=C sort -z | xargs -0 "${sum[@]}"
}

recipe_key() {
  local root
  for root in "${roots[@]}"; do
    [[ -e "$repo/$root" ]] || die "$recipe's input root $root is missing"
  done
  (
    cd "$repo"
    printf '%s\n' "$recipe" "$triple" "$profile" ${cargo_args[@]+"${cargo_args[@]}"}
    printf 'env %s\n' ${declared[@]+"${declared[@]}"}
    cat rust-toolchain.toml
    if [[ -n "$link_target" ]]; then
      printf '%s\n' "$link_target"
      cat scripts/rust-zig-linker.sh scripts/rust-zig-ar.sh
    fi
    input_sums "${roots[@]}"
  ) | sha256 | cut -d' ' -f1
}

ensure_toolchain() {
  local channel installed
  command -v rustup >/dev/null || return 0
  channel="$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$repo/rust-toolchain.toml")"
  [[ -n "$channel" ]] || die "rust-toolchain.toml names no channel"
  installed="$(rustup toolchain list)"
  [[ $'\n'"$installed" == *$'\n'"$channel"-* ]] && return 0
  (cd "$repo/$workspace" && env -u RUSTUP_TOOLCHAIN rustup toolchain install) >&2
}

entry_for() {
  printf '%s/%s/%s' "$store" "$recipe" "$1"
}

link_vars=()

set_link_vars() {
  [[ -n "$link_target" ]] || return 0
  local triple_env upper zig
  triple_env="$(printf '%s' "$triple" | tr '-' '_')"
  upper="$(printf '%s' "$triple_env" | tr '[:lower:]' '[:upper:]')"
  zig="$(vt_zig)"
  [[ -n "$zig" ]] || die "cannot cross-build for $triple: no zig found"
  link_vars=(
    "ATTN_RUST_LINK_TARGET=$link_target"
    "ZIG=$zig"
    "CC_$triple_env=$repo/scripts/rust-zig-linker.sh"
    "AR_$triple_env=$repo/scripts/rust-zig-ar.sh"
    "CARGO_TARGET_${upper}_LINKER=$repo/scripts/rust-zig-linker.sh"
  )
}

# The crate rust/attnd/documents reads the program by a path from its own folder. The full path would name the worktree,
# and mbx then compiles that crate again in every worktree.
build_notebook_sync() {
  local program="$1/$triple/attn-notebook-sync"
  bash "$repo/scripts/build-notebook-sync.sh" "$repo/$workspace/$program" ${link_target:+--target "$triple"} >&2
  link_vars+=("ATTN_NOTEBOOK_SYNC_PROGRAM=../../$program")
}

cargo_build() {
  local messages="$1"
  local build_env=(${link_vars[@]+"${link_vars[@]}"} ${declared[@]+"${declared[@]}"})
  local args=(cargo build --locked --message-format=json-render-diagnostics --target-dir "$target_dir" ${cargo_args[@]+"${cargo_args[@]}"} ${tests_too[@]+"${tests_too[@]}"})
  [[ -z "$link_target" ]] || args+=(--target "$triple")
  (
    cd "$repo/$workspace"
    env -u RUSTUP_TOOLCHAIN ${build_env[@]+"${build_env[@]}"} "${args[@]}"
  ) > "$messages"
}

output_dir() {
  if [[ -n "$link_target" ]]; then
    printf '%s/%s/%s' "$target_dir" "$triple" "$profile"
  else
    printf '%s/%s' "$target_dir" "$profile"
  fi
}

dep_info_paths() {
  awk '
    {
      line = $0
      if (!started) { sub(/^([^:]|\\:)*: */, "", line); started = 1 }
      gsub(/\\ /, "\001", line)
      n = split(line, words, / +/)
      for (i = 1; i <= n; i++) {
        if (words[i] == "" || words[i] == "\\") continue
        gsub("\001", " ", words[i])
        print words[i]
      }
      if ($0 !~ /\\$/) exit
    }
  ' "$1"
}

normalize_paths() {
  awk '
    {
      n = split($0, parts, "/")
      depth = 0
      for (i = 1; i <= n; i++) {
        if (parts[i] == "" || parts[i] == ".") continue
        if (parts[i] == "..") { if (depth > 0) depth--; continue }
        kept[++depth] = parts[i]
      }
      path = ""
      for (i = 1; i <= depth; i++) path = path "/" kept[i]
      print path
    }
  '
}

within() {
  local path="$1" prefix="$2"
  [[ "$path" == "$prefix" || "$path" == "$prefix"/* ]]
}

build_script_stdout() {
  local run_dir="$1"
  if [[ -f "$run_dir/output" ]]; then
    cat "$run_dir/output"
  elif [[ -f "$run_dir/run/stdout" ]]; then
    cat "$run_dir/run/stdout"
  else
    die "no build script output beside $run_dir/out, so $recipe's build script variables cannot be read"
  fi
}

# With shared crates, mbx compiles against a copy of a build script's files in its own folder, named by their content. Such a
# file is an input of this build only when a build script of this build wrote the same one.
is_a_copy_of_a_generated_file() {
  local path="$1" file out_dir
  [[ "$path" == */out-dirs/v1/*/* ]] || return 1
  file="${path##*/out-dirs/v1/}"
  file="${file#*/}"
  while IFS= read -r out_dir; do
    [[ -n "$out_dir" ]] && cmp -s "$path" "$out_dir/$file" && return 0
  done <<< "$2"
  return 1
}

check_inputs() {
  local messages="$1" built_dir="$2" out_dirs profile_rel build_dirs=() build_dir build_outputs=() path paths root allowed outside=() name undeclared=() declared_names=" "
  profile_rel="${built_dir##*"$target_dir"/}"
  while IFS= read -r build_dir; do
    [[ -n "$build_dir" ]] || continue
    build_dirs+=("${build_dir%/}")
    build_outputs+=("$(printf '%s\n' "${build_dir%/}" | normalize_paths)")
  done < <(grep -o '"filenames":\[[^]]*\]' "$messages" | grep -oE "\"[^\"]*/${profile_rel}/" | tr -d '"' | LC_ALL=C sort -u)
  [[ ${#build_dirs[@]} -gt 0 ]] || die "cargo reported no artifact under $profile_rel, so $recipe's rustc dep-info cannot be read"
  depinfo="$built_dir/${depinfo:-$binary.d}"
  [[ -f "$depinfo" ]] || die "cargo wrote no dep-info at $depinfo, so $recipe's inputs cannot be checked"
  local repo_real
  repo_real="$(cd "$repo" && pwd -P)"
  paths="$(dep_info_paths "$depinfo" | normalize_paths | LC_ALL=C sort -u)"
  [[ -n "$paths" ]] || die "no inputs read from $depinfo, so $recipe's inputs cannot be checked"
  out_dirs="$(grep -o '"out_dir":"[^"]*"' "$messages" | sed 's/^"out_dir":"\(.*\)"$/\1/')" || true
  while IFS= read -r path; do
    allowed=""
    for build_dir in "${build_outputs[@]}"; do
      if within "$path" "$build_dir"; then
        allowed=1
        break
      fi
    done
    if [[ -z "$allowed" ]] && within "$path" "$(printf '%s\n' "$target_dir" | normalize_paths)"; then
      allowed=1
    fi
    if [[ -z "$allowed" ]]; then
      for root in "${roots[@]}"; do
        if within "$path" "$repo/$root" || within "$path" "$repo_real/$root"; then
          allowed=1
          break
        fi
      done
    fi
    [[ -n "$allowed" ]] || is_a_copy_of_a_generated_file "$path" "$out_dirs" || outside+=("$path")
  done <<< "$paths"
  if [[ ${#outside[@]} -gt 0 ]]; then
    {
      echo "error: $recipe read files outside its input roots, so the store refuses to keep this build:"
      printf '  %s\n' "${outside[@]}"
      echo "Add each file's root to the $recipe recipe in scripts/lib/rust-build-store.sh, or stop reading it."
    } >&2
    exit 1
  fi

  local entry run_dir script_vars=""
  while IFS= read -r run_dir; do
    script_vars+="$(build_script_stdout "$run_dir" | sed -n 's/^cargo::*rerun-if-env-changed=//p')"$'\n'
  done < <(sed -n 's/\/out$//p' <<< "$out_dirs")
  for entry in ${link_vars[@]+"${link_vars[@]}"} ${declared[@]+"${declared[@]}"}; do declared_names+="${entry%%=*} "; done
  while IFS= read -r name; do
    [[ -n "$name" && "$name" != RUSTUP_TOOLCHAIN ]] || continue
    [[ "$declared_names" != *" $name "* ]] || continue
    printenv "$name" >/dev/null || continue
    undeclared+=("$name")
  done < <(
    {
      { grep -rl -F --include='*.d' --exclude-dir=incremental -e "$repo/" -e "$repo_real/" "${build_dirs[@]}" || true; } |
        while IFS= read -r file; do
          sed -n 's/^# env-dep:\([^=]*\).*/\1/p' "$file"
        done
      printf '%s' "$script_vars"
    } | LC_ALL=C sort -u
  )
  if [[ ${#undeclared[@]} -gt 0 ]]; then
    {
      echo "error: $recipe's build reads environment variables its recipe does not declare, so the store refuses to keep this build:"
      printf '  %s\n' "${undeclared[@]}"
      echo "Unset each one, or declare it in the $recipe recipe in scripts/lib/rust-build-store.sh."
    } >&2
    exit 1
  fi
}

place_by_rename() {
  local source="$1" destination="$2" pending
  mkdir -p "$(dirname "$destination")"
  pending="$(mktemp "$destination.XXXXXX")"
  cp "$source" "$pending"
  chmod 755 "$pending"
  mv -f "$pending" "$destination"
}

evict_idle_entries() {
  find "$store" -mindepth 2 -maxdepth 2 -type d -mmin "+$idle_minutes" -exec rm -rf {} +
}

evict_longest_unused_attnds() {
  local entry newer_kb=0
  while IFS= read -r entry; do
    if ((newer_kb > stored_attnds_limit_gb * 1048576)); then
      rm -rf "$entry"
    else
      newer_kb=$((newer_kb + $(du -sk "$entry" | cut -f1)))
    fi
  done < <(ls -1td "$store"/rust-attnd/*/)
}

ci_caches_this_target_folder() { [[ -n "${GITHUB_ACTIONS:-}" && "$profile" == debug ]]; }

builds_in_the_shared_folder() { [[ "$recipe" == rust-attnd && -z "${ATTN_RUST_ATTND_IN_PLACE:-}" ]] && ! ci_caches_this_target_folder; }

# ATTN_RUST_TESTS_TOO names crates whose tests the gate builds next, as "-p attnd -p attn-git". One call of cargo compiles
# attnd and attnd's tests beside each other. 2026-12-27, oma, all of attnd new: 222 and 223 s one after the other.
build_the_tests_too() {
  local crates
  [[ "$recipe $profile" == 'rust-attnd debug' && -n "${ATTN_RUST_TESTS_TOO:-}" ]] || return 0
  ! rust_builds_take_turns || return 0
  read -r -a crates <<<"$ATTN_RUST_TESTS_TOO"
  tests_too=("${crates[@]}" --bin attnd --tests)
}

wait_for_the_turn() {
  exec 9>"$store/$profile-attnd.lock"
  if ! lock_fd 9 -n; then
    echo "rust-build-store: another $profile build of attnd runs in this machine's folder for them, so this one waits for it" >&2
    lock_fd 9
  fi
  [[ "$profile" == debug ]] || return 0
  # Worktrees from 8ee6e8b3ac up to 196d44d240 lock the debug folder with this one only. Once none is left, take it only
  # when rust_builds_take_turns.
  exec 8>"$(rust_build_turn_lock)"
  if ! lock_fd 8 -n; then
    echo "rust-build-store: another build of Rust holds this machine's turn, so this one waits for it" >&2
    lock_fd 8
  fi
  (($(available_memory_gb) < debug_build_memory_gb)) || return 0
  exec 7>"$store/release-attnd.lock"
  lock_fd 7 -n && return 0
  echo "rust-build-store: a release build of attnd runs on this machine and less than $debug_build_memory_gb GB of memory are left, so this debug build waits for it" >&2
  lock_fd 7
}

is_over_the_limit() {
  local limit="shared_${profile}_limit_gb"
  [[ -d "$1" ]] && (($(du -sk "$1" | cut -f1) > ${!limit} * 1048576))
}

# Cargo reuses what it built only for sources at the same path, so each worktree's build of attnd runs in one folder of
# the machine for its profile, where only files whose content differs are written again.
move_to_the_shared_folder() {
  local inputs wanted held path shared_attnd
  shared_attnd="$(dirname "$store")/attnd-build-$machine_cargo"
  [[ "$profile" == release ]] || shared_attnd+="-$profile"
  # Cargo loads every member of the workspace, also the one that the key leaves out.
  inputs=("${roots[@]}" rust/attn-testworld rust-toolchain.toml .tool-versions scripts/lib/{libghostty-vt,sha256}.sh scripts/rust-zig-{linker,ar}.sh)
  mkdir -p "$shared_attnd"
  if ! cmp -s "$repo/rust-toolchain.toml" "$shared_attnd/rust-toolchain.toml" || is_over_the_limit "$shared_attnd/rust/target"; then
    rm -rf "$shared_attnd/rust/target"
  fi
  wanted="$(cd "$repo" && input_sums "${inputs[@]}" | LC_ALL=C sort)"
  held="$(cd "$shared_attnd" && input_sums "${inputs[@]}" | LC_ALL=C sort)"
  LC_ALL=C comm -13 <(printf '%s\n' "$wanted") <(printf '%s\n' "$held") | cut -c67- | while IFS= read -r path; do
    [[ -n "$path" ]] || continue
    rm -f "$shared_attnd/$path"
    (cd "$shared_attnd" && rmdir -p "$(dirname "$path")" 2>/dev/null) || true
  done
  LC_ALL=C comm -23 <(printf '%s\n' "$wanted") <(printf '%s\n' "$held") | cut -c67- |
    COPYFILE_DISABLE=1 tar -C "$repo" -chf - -T - | tar -C "$shared_attnd" -xmf -
  repo="$shared_attnd"
  target_dir="$repo/$workspace/target"
}

provide() {
  local key entry built_dir
  key="$(recipe_key)"
  entry="$(entry_for "$key")"
  provided="$entry/$binary" provided_stored=1
  if [[ -f "$entry/$binary" ]]; then
    touch "$entry"
    return
  fi
  mkdir -p "$store"
  [[ "$recipe" != rust-attnd ]] || use_the_machines_cargo
  if builds_in_the_shared_folder; then
    wait_for_the_turn
    move_to_the_shared_folder
    key="$(recipe_key)"
    entry="$(entry_for "$key")"
    provided="$entry/$binary"
    [[ ! -f "$provided" ]] || return 0
  fi
  set_link_vars
  [[ "$recipe" != rust-attnd ]] || build_notebook_sync target/notebook-sync 7>&- 8>&- 9>&-
  build_the_tests_too
  messages="$(mktemp "$store/.cargo-messages.XXXXXX")"
  trap 'rm -f "$messages"' EXIT
  cargo_build "$messages" 7>&- 8>&- 9>&-
  built_dir="$(output_dir)"
  check_inputs "$messages" "$built_dir"
  rm -f "$messages"
  if [[ "$(recipe_key)" != "$key" ]]; then
    echo "warning: $recipe's inputs changed during the build, so this binary is not stored" >&2
    provided="$built_dir/$binary" provided_stored=""
    return
  fi
  place_by_rename "$built_dir/$binary" "$entry/$binary"
  evict_idle_entries
  [[ "$recipe" != rust-attnd ]] || evict_longest_unused_attnds
}

provide_in_worktree() {
  local entry
  if ci_caches_this_target_folder; then
    provide
    return
  fi
  entry="$(entry_for "$(recipe_key)")"
  provided="$entry/$binary"
  if [[ -f "$provided" ]]; then
    touch "$entry"
    return
  fi
  use_the_machines_cargo
  unset MBX_INCREMENTAL MBX_SHARE_OUT_DIR MBX_SHARE_WORKSPACE_ROOT MBX_TARGET_VIEWS
  set_link_vars
  [[ "$recipe" != rust-attnd ]] || build_notebook_sync notebook-sync
  cargo_build /dev/null
  provided="$(output_dir)/$binary"
}

provide_variants() {
  local list="$1" name format fault extra keys="" set_dir pending
  local names=() binaries=()
  [[ -f "$list" ]] || die "no variant list at $list"
  while read -r name format fault extra <&3 || [[ -n "$name" ]]; do
    [[ -n "$name" && "$name" != \#* ]] || continue
    [[ -n "$format" && -z "$extra" && ( -z "$fault" || "$fault" == adopt-fault ) ]] ||
      die "$list: '$name $format $fault $extra' is not '<name> <snapshot format> [adopt-fault]'"
    variant_name="$name" variant_format="$format" variant_fault="$fault"
    load_recipe attn-pty-host-variant
    provide
    [[ -n "$provided_stored" ]] || die "pty-host changed while variant $name was building; run again"
    names+=("$name")
    binaries+=("$provided")
    keys+="$name $(basename "$(dirname "$provided")")"$'\n'
  done 3< "$list"
  [[ ${#names[@]} -gt 0 ]] || die "$list lists no variants"
  set_dir="$store/variant-sets/$(printf '%s' "$keys" | sha256 | cut -d' ' -f1)"
  local i
  for i in "${!names[@]}"; do
    if [[ ! -f "$set_dir/${names[$i]}/$binary" ]]; then
      mkdir -p "$set_dir/${names[$i]}"
      pending="$(mktemp "$set_dir/${names[$i]}/$binary.XXXXXX")"
      ln -f "${binaries[$i]}" "$pending"
      mv -f "$pending" "$set_dir/${names[$i]}/$binary"
    fi
  done
  mkdir -p "$set_dir"
  touch "$set_dir"
  printf '%s\n' "$set_dir"
}

command="${1:-}"
[[ $# -gt 0 ]] && shift
name="${1:-}"
[[ $# -gt 0 ]] && shift
target=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) [[ $# -ge 2 ]] || die "--target needs a triple"; target="$2"; shift 2 ;;
    *) die "unknown argument '$1'"$'\n'"$usage" ;;
  esac
done
[[ -n "$name" ]] || die "$usage"

link_target=""
triple="$(host_triple)"
if [[ -n "$target" ]]; then
  link_target="$(zig_link_target "$target")"
  triple="$target"
fi

case "$command" in
  build-env)
    load_recipe "$name"
    set_link_vars
    [[ "$name" != rust-attnd ]] || build_notebook_sync target/notebook-sync
    printf '%s\n' ${link_vars[@]+"${link_vars[@]}"} ${declared[@]+"${declared[@]}"}
    ;;
  provide-variants)
    [[ -z "$target" ]] || die "provide-variants builds for the host only"
    provide_variants "$name"
    ;;
  provide | provide-in-worktree | key | entry | ensure-toolchain)
    [[ "$name" != attn-pty-host-variant ]] || die "variants come from a list: provide-variants <list-file>"
    load_recipe "$name"
    case "$command" in
      provide) provide; printf '%s\n' "$provided" ;;
      provide-in-worktree) provide_in_worktree; printf '%s\n' "$provided" ;;
      key) recipe_key ;;
      entry) entry_for "$(recipe_key)"; echo ;;
      ensure-toolchain) ensure_toolchain ;;
    esac
    ;;
  *) die "$usage" ;;
esac
