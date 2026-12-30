_ui_reset=$'\033[0m'
_ui_header=$'\033[1;36m'
_ui_ok_bold=$'\033[1;32m'
_ui_ok=$'\033[32m'
_ui_active=$'\033[36m'
_ui_dim=$'\033[2m'
_ui_warn=$'\033[1;33m'
_ui_err=$'\033[1;31m'
_ui_clear_line=$'\r\033[K'
_ui_live_open="${_ui_live_open:-0}"

_ui_write() {
  if [[ "${UI_FD:-1}" == 2 ]]; then
    printf "$@" >&2
  else
    printf "$@"
  fi
}

_ui_is_verbose() {
  [[ -n "${V:-}" && "${V:-}" != 0 ]]
}

ui_color_enabled() {
  local fd="${1:-${UI_FD:-1}}"
  case "${ATTN_COLOR:-}" in
    always) return 0 ;;
    never) return 1 ;;
  esac
  [[ -z "${NO_COLOR:-}" ]] || return 1
  if [[ -n "${CLICOLOR_FORCE:-}" && "${CLICOLOR_FORCE:-}" != 0 ]]; then
    return 0
  fi
  [[ "${CLICOLOR:-}" != 0 ]] || return 1
  [[ "${TERM:-}" != dumb ]] || return 1
  [[ -t "$fd" ]]
}

ui_live_end() {
  if [[ "${_ui_live_open:-0}" == 1 ]]; then
    _ui_write '\n'
    _ui_live_open=0
  fi
}

ui_live_clear() {
  if [[ "${_ui_live_open:-0}" == 1 ]]; then
    _ui_write '%s' "$_ui_clear_line"
    _ui_live_open=0
  fi
}

ui_live() {
  local label="$1" text="$2" fd="${UI_FD:-1}"
  [[ -t "$fd" ]] || return 0
  ui_color_enabled "$fd" || return 0
  _ui_write '%s  %-18s %s%s%s' "$_ui_clear_line" "$label" "$_ui_active" "$text" "$_ui_reset"
  _ui_live_open=1
}

ui_section() {
  local title="$1" subtitle="${2:-}" fd="${UI_FD:-1}"
  ui_live_end
  if ui_color_enabled "$fd"; then
    if [[ -n "$subtitle" ]]; then
      _ui_write '%s%s%s %s%s%s\n' "$_ui_header" "$title" "$_ui_reset" "$_ui_dim" "$subtitle" "$_ui_reset"
    else
      _ui_write '%s%s%s\n' "$_ui_header" "$title" "$_ui_reset"
    fi
  else
    if [[ -n "$subtitle" ]]; then
      _ui_write '%s %s\n' "$title" "$subtitle"
    else
      _ui_write '%s\n' "$title"
    fi
  fi
}

ui_row() {
  local label="$1" tone="$2" text="$3" detail="${4:-}" fd="${UI_FD:-1}"
  local prefix="" sgr="" suffix=""
  if [[ "${_ui_live_open:-0}" == 1 ]]; then
    prefix="$_ui_clear_line"
    _ui_live_open=0
  fi
  if [[ -n "$detail" ]]; then
    case "$detail" in
      \(* | ·*) suffix="$detail" ;;
      *) suffix="· $detail" ;;
    esac
  fi
  if ui_color_enabled "$fd"; then
    case "$tone" in
      ok) sgr="$_ui_ok" ;;
      ok_bold) sgr="$_ui_ok_bold" ;;
      active) sgr="$_ui_active" ;;
      dim) sgr="$_ui_dim" ;;
      warn) sgr="$_ui_warn" ;;
      err) sgr="$_ui_err" ;;
      *) sgr="" ;;
    esac
    if [[ -n "$suffix" ]]; then
      if [[ -n "$sgr" ]]; then
        _ui_write '%s  %-18s %s%s%s %s%s%s\n' "$prefix" "$label" "$sgr" "$text" "$_ui_reset" "$_ui_dim" "$suffix" "$_ui_reset"
      else
        _ui_write '%s  %-18s %s %s%s%s\n' "$prefix" "$label" "$text" "$_ui_dim" "$suffix" "$_ui_reset"
      fi
    else
      if [[ -n "$sgr" ]]; then
        _ui_write '%s  %-18s %s%s%s\n' "$prefix" "$label" "$sgr" "$text" "$_ui_reset"
      else
        _ui_write '%s  %-18s %s\n' "$prefix" "$label" "$text"
      fi
    fi
  else
    if [[ -n "$suffix" ]]; then
      _ui_write '%s  %-18s %s %s\n' "$prefix" "$label" "$text" "$suffix"
    else
      _ui_write '%s  %-18s %s\n' "$prefix" "$label" "$text"
    fi
  fi
}

_ui_run_in() {
  local dir="$1"
  shift
  (cd "$dir" && "$@")
}

ui_quiet() {
  local label="$1"
  shift
  local started=$SECONDS rc=0
  if _ui_is_verbose; then
    ui_live_end
    "$@" || rc=$?
    if [[ "$rc" -eq 0 ]]; then
      ui_row "$label" ok "ok" "$((SECONDS - started))s"
    else
      ui_row "$label" err "failed" "(exit $rc)"
    fi
    return "$rc"
  fi
  local tmp="${TMPDIR:-/tmp}" log
  log="$(mktemp "${tmp%/}/attn-ui.XXXXXX")"
  "$@" </dev/null >"$log" 2>&1 || rc=$?
  if [[ "$rc" -eq 0 ]]; then
    rm -f "$log"
    ui_row "$label" ok "ok" "$((SECONDS - started))s"
    return 0
  fi
  ui_live_end
  if [[ -s "$log" ]]; then
    cat "$log" >&2
  fi
  rm -f "$log"
  ui_row "$label" err "failed" "(exit $rc)"
  return "$rc"
}

ui_quiet_in() {
  local dir="$1" label="$2"
  shift 2
  ui_quiet "$label" _ui_run_in "$dir" "$@"
}

ui_stream() {
  local label="$1"
  shift
  local started=$SECONDS rc=0
  ui_live_end
  "$@" || rc=$?
  if [[ "$rc" -eq 0 ]]; then
    ui_row "$label" ok "ok" "$((SECONDS - started))s"
  else
    ui_row "$label" err "failed" "(exit $rc)"
  fi
  return "$rc"
}

ui_stream_in() {
  local dir="$1" label="$2"
  shift 2
  ui_stream "$label" _ui_run_in "$dir" "$@"
}

ui_codesign() {
  if _ui_is_verbose; then
    codesign "$@"
    return $?
  fi
  local tmp="${TMPDIR:-/tmp}" log rc=0
  log="$(mktemp "${tmp%/}/attn-codesign.XXXXXX")"
  codesign "$@" >"$log" 2>&1 || rc=$?
  if [[ "$rc" -ne 0 && -s "$log" ]]; then
    cat "$log" >&2
  fi
  rm -f "$log"
  return "$rc"
}
