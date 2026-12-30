#!/usr/bin/env bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/libghostty-vt.sh"
source "$(dirname "${BASH_SOURCE[0]}")/build-ui.sh"
source "$(dirname "${BASH_SOURCE[0]}")/kiln.sh"
source "$(dirname "${BASH_SOURCE[0]}")/lock-fd.sh"
source "$(dirname "${BASH_SOURCE[0]}")/machine-cargo.sh"

UI_FD=2

readonly usage="usage: rust-build-store.sh provide <recipe> [--target TRIPLE]
       rust-build-store.sh provide-in-worktree <recipe> [--target TRIPLE]
       rust-build-store.sh provide-variants <list-file>
       rust-build-store.sh key <recipe> [--target TRIPLE]
       rust-build-store.sh entry <recipe> [--target TRIPLE]
       rust-build-store.sh ensure-toolchain <recipe> [--target TRIPLE]
       rust-build-store.sh build-env <recipe> [--target TRIPLE]
recipes: attn attn-pty-host attn-app attn-cef-helper attn-module-check attnd-linked rust-attnd"
readonly idle_minutes=$((7 * 24 * 60))
repo="$vt_repo_dir"
store="$(dirname "$(vt_cache_root)")/rust-builds"
readonly store
# A stored attnd was last asked for at most 6.8 hours after its build, 99% of them within 1.1. The busiest 6.8
# hours made 37 GB of them, the busiest 24 hours 69 (ai-sandbox, 2026-12-27).
# A Mac has less disk to give. Its busiest 6.8 hours made 15 GB, and the store held 39 GB there that day.
readonly stored_attnds_limit_gb=$([ "$(uname -s)" = Darwin ] && echo 20 || echo 60)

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

load_app_profile() {
  case "${ATTN_RUST_APP_PROFILE:-source}" in
    source) profile=source cargo_args=(--profile source "$@") ;;
    release) profile=release cargo_args=(--release "$@") ;;
    debug) profile=debug cargo_args=("$@") ;;
    *) die "ATTN_RUST_APP_PROFILE is '$ATTN_RUST_APP_PROFILE'; it takes source, release or debug" ;;
  esac
}

load_recipe() {
  recipe="$1"
  declared=()
  target_dir=""
  depinfo=""
  local vt="third_party/ghostty-vt/$(vt_platform)"
  local app_manifest
  app_manifest=(native/{Cargo.toml,Cargo.lock,clippy.toml,.cargo})
  local app_workspace=("${app_manifest[@]}" native/crates native/vendor/luau0-src native/cli/protocol)
  case "$recipe" in
    attn)
      workspace=cli binary=attn profile=release
      cargo_args=(--release)
      case "${ATTN_RUST_CLI_PROFILE:-release}" in
        release) ;;
        public) profile=public cargo_args=(--profile public) ;;
        debug) profile=debug cargo_args=() ;;
        *) die "ATTN_RUST_CLI_PROFILE is '$ATTN_RUST_CLI_PROFILE'; it takes release, public or debug" ;;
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
      workspace=native binary=attn-app
      load_app_profile -p attn-app
      roots=("${app_workspace[@]}" native/rust/Cargo.toml native/rust/attn-{livedoc,markdown}/{Cargo.toml,src} native/rust/attn-stamp internal/modules/builtin internal/chromium/engine.lock
        internal/colors/schemes ghostty-vt-native.lock ghostty-vt-wasm.lock scripts/snapshot-format.sh "$vt/lib" "$vt/include")
      ;;
    attn-cef-helper)
      workspace=native binary=attn-cef-helper
      load_app_profile -p attn-cef-helper
      roots=("${app_manifest[@]}" native/crates/attn-cef-helper internal/chromium/engine.lock)
      ;;
    attn-module-check)
      workspace=native binary=attn-module-check
      load_app_profile -p attn-tile --bin attn-module-check
      roots=("${app_manifest[@]}" native/crates/{attn-features,attn-tile,attn-ui,rune-luau} native/vendor/luau0-src native/cli/protocol internal/modules/builtin internal/colors/schemes)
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
        internal/modules/{attn.d.luau,board.md,builtin,guide.md,luau.md,programs.md,surface.md} internal/surface/{guide.md,reference.md}
        internal/daemon/agent_tools_generated.json internal/daemon/artifact_page internal/claudemod/mod internal/harness/internal/acp/pi internal/harness/internal/marks internal/harness/internal/opencode/observer internal/script/prelude.js
        cmd/attn-notebook-sync go.mod go.sum scripts/build-notebook-sync.sh)
      while IFS= read -r crate; do roots+=("$crate"); done < <(cd "$repo" && compgen -G 'rust/attn*' | grep -vx rust/attn-testworld)
      declared=("ATTN_PTY_HOST_SNAPSHOT_FORMAT=$(bash "$repo/scripts/snapshot-format.sh")")
      if [[ "$profile" == debug ]]; then
        declared+=(
          "CARGO_PROFILE_DEV_DEBUG=none"
          "CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=none"
        )
      fi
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
  find -L "${present[@]}" \( -path "$workspace/target" -o -path rust/attnd-linked/target \) -prune -o -type f ! -name '._*' -print0 |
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
  local channel installed targets
  command -v rustup >/dev/null || return 0
  channel="$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$repo/rust-toolchain.toml")"
  [[ -n "$channel" ]] || die "rust-toolchain.toml names no channel"
  installed="$(rustup toolchain list)"
  if [[ $'\n'"$installed" != *$'\n'"$channel"-* ]]; then
    (cd "$repo/$workspace" && env -u RUSTUP_TOOLCHAIN rustup toolchain install) >&2
  fi
  if [[ -n "$cross_target" ]]; then
    targets="$(cd "$repo/$workspace" && env -u RUSTUP_TOOLCHAIN rustup target list --installed)"
    if [[ $'\n'"$targets"$'\n' != *$'\n'"$triple"$'\n'* ]]; then
      (cd "$repo/$workspace" && env -u RUSTUP_TOOLCHAIN rustup target add "$triple") >&2
    fi
  fi
}

entry_for() {
  printf '%s/%s/%s' "$store" "$recipe" "$1"
}

link_vars=()

set_link_vars() {
  local triple_env upper zig
  triple_env="$(printf '%s' "$triple" | tr '-' '_')"
  upper="$(printf '%s' "$triple_env" | tr '[:lower:]' '[:upper:]')"
  if [[ -n "$link_target" ]]; then
    zig="$(vt_zig)"
    [[ -n "$zig" ]] || die "cannot cross-build for $triple: no zig found"
    link_vars=(
      "ATTN_RUST_LINK_TARGET=$link_target"
      "ZIG=$zig"
      "CC_$triple_env=$repo/scripts/rust-zig-linker.sh"
      "AR_$triple_env=$repo/scripts/rust-zig-ar.sh"
      "CARGO_TARGET_${upper}_LINKER=$repo/scripts/rust-zig-linker.sh"
    )
  fi
}

notebook_sync_section=""

notebook_sync_key() {
  (
    cd "$repo"
    printf '%s\n' attn-notebook-sync "$triple"
    go version
    input_sums cmd/attn-notebook-sync go.mod go.sum scripts/build-notebook-sync.sh
  ) | sha256 | cut -d' ' -f1
}

provide_notebook_sync_section() {
  local sync_key sync_entry sync_section sync_bin sync_sum pending
  sync_key="$(notebook_sync_key)"
  sync_entry="$store/attn-notebook-sync/$sync_key"
  sync_section="$sync_entry/section"
  if [[ -f "$sync_section" ]]; then
    touch "$sync_entry"
    notebook_sync_section="$sync_section"
    return
  fi
  mkdir -p "$store"
  sync_bin="$(mktemp "$store/.notebook-sync.XXXXXX")"
  pending="$(mktemp "$store/.notebook-sync-section.XXXXXX")"
  if ! bash "$repo/scripts/build-notebook-sync.sh" "$sync_bin" >&2; then
    rm -f "$sync_bin" "$pending"
    return 1
  fi
  sync_sum="$(sha256 "$sync_bin" | cut -d' ' -f1)"
  if ! {
    printf 'attn-notebook-sync sha256:%s' "$sync_sum"
    gzip -c "$sync_bin"
  } >"$pending"; then
    rm -f "$sync_bin" "$pending"
    return 1
  fi
  rm -f "$sync_bin"
  mkdir -p "$sync_entry"
  mv -f "$pending" "$sync_section"
  notebook_sync_section="$sync_section"
}

# The crate rust/attnd/documents (on Linux) and rust/attnd (on macOS) read the program by a path from their own folder.
# The full path would name the worktree, and mbx then compiles that crate again in every worktree.
build_notebook_sync() {
  if [[ "$triple" == *-apple-darwin ]]; then
    provide_notebook_sync_section
    local section="$1/$triple/attn-notebook-sync.section"
    mkdir -p "$(dirname "$repo/$workspace/$section")"
    if ! cmp -s "$notebook_sync_section" "$repo/$workspace/$section"; then
      cp "$notebook_sync_section" "$repo/$workspace/$section"
    fi
    link_vars+=("ATTN_NOTEBOOK_SYNC_SECTION=../$section")
    return
  fi
  local program="$1/$triple/attn-notebook-sync"
  bash "$repo/scripts/build-notebook-sync.sh" "$repo/$workspace/$program" ${link_target:+--target "$triple"} >&2
  link_vars+=("ATTN_NOTEBOOK_SYNC_PROGRAM=../../$program")
}

cargo_build() {
  local messages="$1"
  local build_env=(${link_vars[@]+"${link_vars[@]}"} ${declared[@]+"${declared[@]}"})
  local args=(cargo build --locked --message-format=json-render-diagnostics --target-dir "$target_dir" ${cargo_args[@]+"${cargo_args[@]}"})
  [[ -z "$cross_target" ]] || args+=(--target "$triple")
  (
    cd "$repo/$workspace"
    env -u RUSTUP_TOOLCHAIN -u CI KILN=local ${build_env[@]+"${build_env[@]}"} "${args[@]}"
  ) > "$messages"
}

output_dir() {
  if [[ -n "$cross_target" ]]; then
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

paths_outside() {
  local allowed="$1" paths="$2"
  awk '
    NR == FNR { allowed[$0]; next }
    {
      n = split($0, parts, "/")
      ancestor = parts[1]
      inside = ancestor in allowed
      for (i = 2; i <= n && !inside; i++) {
        ancestor = ancestor "/" parts[i]
        inside = ancestor in allowed
      }
      if (!inside) print
    }
  ' <(printf '%s\n' "$allowed") <(printf '%s\n' "$paths")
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

check_inputs() {
  local messages="$1" built_dir="$2" profile_rel build_dirs=() build_dir paths root allowed outside name undeclared=() declared_names=" "
  profile_rel="${built_dir##*"$target_dir"/}"
  while IFS= read -r build_dir; do
    [[ -n "$build_dir" ]] || continue
    build_dirs+=("${build_dir%/}")
  done < <(grep -o '"filenames":\[[^]]*\]' "$messages" | grep -oE "\"[^\"]*/${profile_rel}/" | tr -d '"' | LC_ALL=C sort -u)
  [[ ${#build_dirs[@]} -gt 0 ]] || die "cargo reported no artifact under $profile_rel, so $recipe's rustc dep-info cannot be read"
  depinfo="$built_dir/${depinfo:-$binary.d}"
  [[ -f "$depinfo" ]] || die "cargo wrote no dep-info at $depinfo, so $recipe's inputs cannot be checked"
  local repo_real
  repo_real="$(cd "$repo" && pwd -P)"
  paths="$(dep_info_paths "$depinfo" | normalize_paths | LC_ALL=C sort -u)"
  [[ -n "$paths" ]] || die "no inputs read from $depinfo, so $recipe's inputs cannot be checked"
  allowed="$(
    printf '%s\n' "${build_dirs[@]}" "$target_dir" | normalize_paths
    for root in "${roots[@]}"; do printf '%s\n' "$repo/$root" "$repo_real/$root"; done
  )"
  outside="$(paths_outside "$allowed" "$paths")"
  if [[ -n "$outside" ]]; then
    {
      echo "error: $recipe read files outside its input roots, so the store refuses to keep this build:"
      printf '%s\n' "$outside" | sed 's/^/  /'
      echo "Add each file's root to the $recipe recipe in scripts/lib/rust-build-store.sh, or stop reading it."
    } >&2
    exit 1
  fi

  local entry run_dir script_vars=""
  while IFS= read -r run_dir; do
    script_vars+="$(build_script_stdout "$run_dir" | sed -n 's/^cargo::*rerun-if-env-changed=//p')"$'\n'
  done < <(grep -o '"out_dir":"[^"]*"' "$messages" | sed 's/^"out_dir":"\(.*\)\/out"$/\1/')
  for entry in ${link_vars[@]+"${link_vars[@]}"} ${declared[@]+"${declared[@]}"}; do declared_names+="${entry%%=*} "; done
  while IFS= read -r name; do
    [[ -n "$name" && "$name" != RUSTUP_TOOLCHAIN && "$name" != CI ]] || continue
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

evict_longest_unused() {
  local limit_gb="$1" entry newer_kb=0
  shift
  while IFS= read -r entry; do
    if ((newer_kb > limit_gb * 1048576)); then
      rm -rf "$entry"
    else
      newer_kb=$((newer_kb + $(du -sk "$entry" | cut -f1)))
    fi
  done < <(ls -1td "$@")
}

# ATTN_BUILD_STORE_LIMIT_GB bounds the entries of all recipes together, however long ago they were used.
clean_the_store() {
  if [[ -n "${ATTN_BUILD_STORE_LIMIT_GB:-}" ]]; then
    evict_longest_unused "$ATTN_BUILD_STORE_LIMIT_GB" "$store"/*/*/
    return
  fi
  evict_idle_entries
  [[ "$recipe" != rust-attnd ]] || evict_longest_unused "$stored_attnds_limit_gb" "$store"/rust-attnd/*/
}

ci_caches_this_target_folder() { [[ -n "${GITHUB_ACTIONS:-}" && "$profile" == debug ]]; }

recipe_label() {
  case "$recipe" in
    rust-attnd) printf 'attnd' ;;
    attn-pty-host-variant) printf 'attn-pty-host' ;;
    *) printf '%s' "$recipe" ;;
  esac
}

kiln_parse_route_line() {
  local line="$1" mode="" worker=""
  line="${line#"${line%%[! ]*}"}"
  case "$line" in
    "Kiln Using cached build from "*)
      mode=cache
      worker="${line#Kiln Using cached build from }"
      ;;
    "Kiln Building on "*)
      mode=build
      worker="${line#Kiln Building on }"
      ;;
    "Kept result of the same build on "*)
      mode=cache
      worker="${line#Kept result of the same build on }"
      ;;
    "Building on "*)
      mode=build
      worker="${line#Building on }"
      ;;
    *) return 1 ;;
  esac
  case "$worker" in
    "" | *[[:space:]]*) return 1 ;;
  esac
  printf '%s %s\n' "$mode" "$worker"
}

kiln_supports_recipe() {
  kiln_is_configured || return 1
  [[ "$profile" != public ]] || return 1
  [[ "$triple" == aarch64-apple-darwin || "$triple" == x86_64-unknown-linux-gnu ]] || return 1
  [[ -f "$repo/$workspace/kiln.toml" || -f "$repo/kiln.toml" ]] || return 1
  case "$recipe" in
    attn-app | attn-pty-host | attn-pty-host-variant)
      if [[ -f "$repo/ghostty-vt.pin" && -f "$repo/ghostty-vt-native.lock" ]]; then
        [[ "$(vt_key)" == "$(vt_lock_field key)" ]] || return 1
      fi
      ;;
  esac
  return 0
}

kiln_try_provide() {
  local key="$1" entry="$2" started=$SECONDS label
  label="$(recipe_label)"
  kiln_supports_recipe || return 1
  local kiln_bin real_cargo kiln_tmp kiln_target kiln_fifo kiln_sentinel
  kiln_bin="$(kiln_bin_path)" || return 1
  real_cargo="$(kiln_real_cargo)" || return 1
  [[ -n "$real_cargo" ]] || return 1

  kiln_tmp="$(mktemp -d "$store/.kiln-build.XXXXXX")"
  kiln_target="$kiln_tmp/target"
  kiln_fifo="$kiln_tmp/stream.fifo"
  kiln_sentinel="$kiln_tmp/cargo-sentinel"
  local kiln_sync_dir="" kiln_sync_locked="" kiln_cwd="$repo/$workspace" kiln_pid=""
  cleanup_kiln_provide() {
    if [[ -n "${kiln_pid:-}" ]]; then
      kill "$kiln_pid" 2>/dev/null || true
      wait "$kiln_pid" 2>/dev/null || true
      kiln_pid=""
    fi
    ui_live_end
    rm -rf "$kiln_tmp"
    if [[ -n "$kiln_sync_dir" ]]; then
      rm -rf "$kiln_sync_dir"
      kiln_sync_dir=""
    fi
    if [[ -n "$kiln_sync_locked" ]]; then
      exec 5>&-
      kiln_sync_locked=""
    fi
  }
  trap cleanup_kiln_provide EXIT
  trap 'cleanup_kiln_provide; exit 130' INT
  trap 'cleanup_kiln_provide; exit 143' TERM

  cat > "$kiln_sentinel" <<'SH'
#!/usr/bin/env bash
case "${1:-}" in
  -vV | metadata) exec "$ATTN_REAL_CARGO" "$@" ;;
  *) exit 86 ;;
esac
SH
  chmod +x "$kiln_sentinel"

  local build_env=(${declared[@]+"${declared[@]}"})
  local kiln_mode_env=()
  if [[ -n "$cross_target" && -z "${KILN:-}" ]]; then
    kiln_mode_env=("KILN=remote")
  fi
  if [[ "$recipe" == rust-attnd ]]; then
    if [[ "$triple" == *-apple-darwin ]]; then
      if ! provide_notebook_sync_section; then
        cleanup_kiln_provide
        trap - EXIT INT TERM
        return 1
      fi
      build_env+=("KILN_MAC_LINK_SECTCREATE=attnd:__DATA:__attn_sync:$notebook_sync_section")
    else
      if [[ -f "$repo/rust/attnd/kiln.toml" ]]; then
        kiln_cwd="$repo/rust/attnd"
      fi
      local sync_lock_id sync_staged sync_rel
      sync_lock_id="$(printf '%s' "$repo" | sha256 | cut -c1-16)"
      exec 5>"$store/.kiln-sync-$sync_lock_id.lock"
      lock_fd 5
      kiln_sync_locked=1
      if [[ -f "$entry/$binary" ]]; then
        touch "$entry"
        [[ "${ATTN_MAKE_UI:-0}" != 1 ]] || ui_row "$label" dim "cached"
        cleanup_kiln_provide
        trap - EXIT INT TERM
        return 0
      fi
      sync_staged="$kiln_tmp/attn-notebook-sync"
      if ! bash "$repo/scripts/build-notebook-sync.sh" "$sync_staged" ${link_target:+--target "$triple"} >&2; then
        cleanup_kiln_provide
        trap - EXIT INT TERM
        return 1
      fi
      kiln_sync_dir="$repo/rust/.kiln-notebook-sync"
      sync_rel=".kiln-notebook-sync/$triple/attn-notebook-sync"
      mkdir -p "$repo/rust/.kiln-notebook-sync/$triple"
      mv -f "$sync_staged" "$repo/rust/$sync_rel"
      build_env+=("ATTN_NOTEBOOK_SYNC_PROGRAM=../../$sync_rel")
    fi
  fi

  local args=(cargo build --locked --target-dir "$kiln_target" ${cargo_args[@]+"${cargo_args[@]}"})
  [[ -z "$cross_target" ]] || args+=(--target "$triple")

  local kiln_color_env=()
  if [[ "${CARGO_TERM_COLOR:-auto}" == auto ]] && ui_color_enabled 2; then
    kiln_color_env=("CARGO_TERM_COLOR=always")
  fi

  mkfifo "$kiln_fifo"

  local status=0 last_mode="" last_worker="" saw_diag=0
  local raw_line clean csi=$'\033[' before after stripped parsed mode worker
  set +e
  (
    cd "$kiln_cwd" && exec env -u RUSTUP_TOOLCHAIN -u CI -u CARGO_INCREMENTAL \
      ATTN_REAL_CARGO="$real_cargo" \
      KILN_CARGO="$kiln_sentinel" \
      ${kiln_mode_env[@]+"${kiln_mode_env[@]}"} \
      ${kiln_color_env[@]+"${kiln_color_env[@]}"} \
      ${build_env[@]+"${build_env[@]}"} \
      "$kiln_bin" "${args[@]}"
  ) 5>&- >"$kiln_fifo" 2>&1 &
  kiln_pid=$!

  while IFS= read -r raw_line || [[ -n "$raw_line" ]]; do
    clean="${raw_line%$'\r'}"
    while [[ "$clean" == *"$csi"* ]]; do
      before="${clean%%"$csi"*}"
      after="${clean#*"$csi"}"
      stripped="${after#*[[:alpha:]]}"
      [[ "$stripped" != "$after" ]] || break
      clean="${before}${stripped}"
    done
    if parsed="$(kiln_parse_route_line "$clean")"; then
      mode="${parsed%% *}"
      worker="${parsed#* }"
      last_mode="$mode"
      last_worker="$worker"
      if [[ "$saw_diag" -eq 0 ]]; then
        if [[ "$mode" == cache ]]; then
          ui_live "$label" "fetching from ${worker}…"
        else
          ui_live "$label" "building on ${worker}…"
        fi
      fi
    else
      saw_diag=1
      ui_live_end
      printf '%s\n' "$raw_line" >&2
    fi
  done < "$kiln_fifo"

  wait "$kiln_pid"
  status=$?
  kiln_pid=""
  set -e

  if [[ -n "$kiln_sync_dir" ]]; then
    rm -rf "$kiln_sync_dir"
    kiln_sync_dir=""
  fi
  if [[ -n "$kiln_sync_locked" ]]; then
    exec 5>&-
    kiln_sync_locked=""
  fi

  if [[ "$status" == 101 || "$status" == 130 ]]; then
    ui_row "$label" err "failed" "(exit $status)"
    cleanup_kiln_provide
    trap - EXIT INT TERM
    exit "$status"
  fi
  if [[ "$status" != 0 ]]; then
    ui_live_clear
    cleanup_kiln_provide
    trap - EXIT INT TERM
    return 1
  fi

  local built_bin
  if [[ -n "$cross_target" ]]; then
    built_bin="$kiln_target/$triple/$profile/$binary"
  else
    built_bin="$kiln_target/$profile/$binary"
  fi
  if [[ ! -f "$built_bin" ]]; then
    ui_live_end
    echo "rust-build-store: kiln produced no $binary at $built_bin, so $recipe is compiled here" >&2
    cleanup_kiln_provide
    trap - EXIT INT TERM
    return 1
  fi
  if [[ "$recipe" == rust-attnd && -f "$repo/scripts/check-attnd-carries-sync.sh" ]]; then
    if ! bash "$repo/scripts/check-attnd-carries-sync.sh" "$built_bin" >&2; then
      ui_live_end
      echo "rust-build-store: kiln built attnd without attn-notebook-sync, so it is compiled here" >&2
      cleanup_kiln_provide
      trap - EXIT INT TERM
      return 1
    fi
  fi

  if [[ "$(recipe_key)" != "$key" ]]; then
    ui_live_end
    echo "warning: $recipe's inputs changed during the build, so this binary is not stored" >&2
    place_by_rename "$built_bin" "$(output_dir)/$binary"
    provided="$(output_dir)/$binary" provided_stored=""
  else
    place_by_rename "$built_bin" "$entry/$binary"
  fi

  local elapsed=$((SECONDS - started))
  if [[ "$last_mode" == cache && -n "$last_worker" ]]; then
    ui_row "$label" ok_bold "kiln cache" "(${last_worker}) · ${elapsed}s"
  elif [[ "$last_mode" == build && -n "$last_worker" ]]; then
    ui_row "$label" ok_bold "kiln build" "(${last_worker}) · ${elapsed}s"
  else
    ui_row "$label" ok_bold "kiln" "${elapsed}s"
  fi
  cleanup_kiln_provide
  trap - EXIT INT TERM
  return 0
}

provide() {
  local key entry built_dir label
  label="$(recipe_label)"
  key="$(recipe_key)"
  entry="$(entry_for "$key")"
  provided="$entry/$binary" provided_stored=1
  if [[ -f "$provided" ]]; then
    touch "$entry"
    [[ "${ATTN_MAKE_UI:-0}" != 1 ]] || ui_row "$label" dim "cached"
    return
  fi
  mkdir -p "$store"
  if kiln_try_provide "$key" "$entry"; then
    clean_the_store
    return
  fi
  [[ "$recipe" != rust-attnd ]] || use_the_machines_cargo
  messages="$(mktemp "$store/.cargo-messages.XXXXXX")"
  trap 'rm -f "$messages"' EXIT
  set_link_vars
  local started=$SECONDS rc=0
  ui_row "$label" active "compiling locally…"
  [[ "$recipe" != rust-attnd ]] || build_notebook_sync target/notebook-sync
  cargo_build "$messages" || rc=$?
  if [[ "$rc" -ne 0 ]]; then
    ui_row "$label" err "failed" "(exit $rc)"
    exit "$rc"
  fi
  built_dir="$(output_dir)"
  check_inputs "$messages" "$built_dir"
  rm -f "$messages"
  if [[ "$(recipe_key)" != "$key" ]]; then
    trap - EXIT
    echo "warning: $recipe's inputs changed during the build, so this binary is not stored" >&2
    provided="$built_dir/$binary" provided_stored=""
    ui_row "$label" ok_bold "built locally" "$((SECONDS - started))s"
    return
  fi
  place_by_rename "$built_dir/$binary" "$entry/$binary"
  trap - EXIT
  ui_row "$label" ok_bold "built locally" "$((SECONDS - started))s"
  clean_the_store
}

provide_in_worktree() {
  local entry key label
  if ci_caches_this_target_folder; then
    provide
    return
  fi
  label="$(recipe_label)"
  key="$(recipe_key)"
  entry="$(entry_for "$key")"
  provided="$entry/$binary"
  if [[ -f "$provided" ]]; then
    touch "$entry"
    [[ "${ATTN_MAKE_UI:-0}" != 1 ]] || ui_row "$label" dim "cached"
    return
  fi
  mkdir -p "$store"
  if kiln_try_provide "$key" "$entry"; then
    clean_the_store
    return
  fi
  use_the_machines_cargo
  unset MBX_INCREMENTAL MBX_SHARE_OUT_DIR MBX_SHARE_WORKSPACE_ROOT MBX_TARGET_VIEWS
  set_link_vars
  local started=$SECONDS rc=0
  ui_row "$label" active "compiling locally…"
  [[ "$recipe" != rust-attnd ]] || build_notebook_sync notebook-sync
  cargo_build /dev/null || rc=$?
  if [[ "$rc" -ne 0 ]]; then
    ui_row "$label" err "failed" "(exit $rc)"
    exit "$rc"
  fi
  provided="$(output_dir)/$binary"
  ui_row "$label" ok_bold "built locally" "$((SECONDS - started))s"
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

main() {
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

  host="$(host_triple)"
  triple="$host"
  link_target=""
  cross_target=""
  if [[ -n "$target" ]]; then
    triple="$target"
    link_target="$(zig_link_target "$target")"
    cross_target=1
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
}

[[ "${BASH_SOURCE[0]}" != "$0" ]] || main "$@"
