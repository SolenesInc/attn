# Shared kiln detection and invocation helpers for attn's build store and landing gates.

kiln_home_dir() {
  printf '%s' "${KILN_HOME:-$HOME/.kiln}"
}

kiln_bin_path() {
  command -v kiln 2>/dev/null || return 1
}

kiln_cargo_wrapper() {
  local kiln_bin dir
  kiln_bin="$(kiln_bin_path)" || return 1
  dir="$(dirname "$kiln_bin")"
  [[ -x "$dir/cargo" ]] || return 1
  printf '%s' "$dir/cargo"
}

kiln_is_configured() {
  [[ "${KILN:-}" != local ]] || return 1
  if [[ -z "${KILN_CI_PROXY:-}" ]]; then
    local home
    home="$(kiln_home_dir)"
    [[ -s "$home/server" && -s "$home/key" ]] || return 1
  fi
  kiln_cargo_wrapper >/dev/null 2>&1
}

kiln_enable_for_landing() {
  local wrapper dir
  wrapper="$(kiln_cargo_wrapper)" || return 1
  dir="$(dirname "$wrapper")"
  export KILN_PRIORITY=landing MBX_TARGET_VIEWS=false
  case ":$PATH:" in
    ":$dir:"*) ;;
    *) export PATH="$dir:$PATH" ;;
  esac
}

kiln_real_cargo() {
  local wrapper dir rest=""
  wrapper="$(kiln_cargo_wrapper 2>/dev/null || true)"
  local IFS=:
  for dir in $PATH; do
    [[ -n "$dir" ]] || continue
    if [[ -n "$wrapper" && "$dir/cargo" -ef "$wrapper" ]]; then
      continue
    fi
    rest="${rest:+$rest:}$dir"
  done
  unset IFS
  PATH="$rest" command -v cargo 2>/dev/null
}
