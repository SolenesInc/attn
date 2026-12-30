#!/usr/bin/env bash
set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/build-ui.sh"

instance="${INSTANCE:-}"
attn="${BUILT_ATTN:?BUILT_ATTN must name the attn binary that resolves instance paths}"
select_unset="${INSTANCE_SELECT_UNSET:?INSTANCE_SELECT_UNSET must carry the env -u flags}"
routing_vars="${INSTANCE_ROUTING_VARS:?INSTANCE_ROUTING_VARS must list the routing variables}"
worktree="${WORKTREE:-$PWD}"

app_name="$("${attn}" instance resolve --instance "${instance}" --field appName)"
ws_port="$("${attn}" instance resolve --instance "${instance}" --field wsPort)"
label="$("${attn}" instance resolve --instance "${instance}" --field label)"
app_bundle="$("${attn}" instance resolve --instance "${instance}" --field appPath)"
app_binary="$("${attn}" instance resolve --instance "${instance}" --field appDaemon)"

if [[ "$(uname -s)" == "Darwin" ]]; then
  staged="native/target/staged/${app_name}.app"
else
  staged="native/target/staged/linux-tree/${app_name}"
fi

if [[ ! -d "${staged}" ]]; then
  echo "No staged app tree at ${staged}; run \`make install${instance:+ INSTANCE=${instance}}\` to build one, or download the one a build job uploaded" >&2
  exit 1
fi

ui_section "Installing attn" "(${label}${instance:+, port ${ws_port}})"
mkdir -p "$(dirname "${app_bundle}")"
# Quit a running instance first. macOS keeps the running image via mmap,
# so rm -rf + cp alone would leave an old process out of a deleted bundle.
stop_app=("${attn}" instance stop-app --instance "${instance}")
if [[ "${label}" == "default" ]]; then
  stop_app+=(--force)
fi
"${stop_app[@]}" >/dev/null
rm -rf "${app_bundle}"
if [[ "$(uname -s)" == "Darwin" ]]; then
  cp -cR "${staged}" "${app_bundle}"
else
  cp -r "${staged}" "${app_bundle}"
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
  "${attn}" instance register-scheme --instance "${instance}"
  loadable="$(/sbin/ldconfig -p 2>/dev/null || true)"
  if [[ "${loadable}" != *libxkbcommon-x11.so.0* ]]; then
    ui_row "x11" warn "libxkbcommon-x11 missing" "apt install libxkbcommon-x11-0; the app opens no window over X11 until it is installed"
  fi
fi

run_daemon_ensure() {
  if _ui_is_verbose; then
    "$@" >/dev/null
    return $?
  fi
  local log rc=0
  log="$(mktemp "${TMPDIR:-/tmp}/attn-daemon-ensure.XXXXXX")"
  "$@" >"$log" 2>&1 || rc=$?
  if [[ "$rc" -ne 0 && -s "$log" ]]; then
    cat "$log" >&2
  fi
  rm -f "$log"
  return "$rc"
}

if [[ -n "${instance}" ]]; then
  leaked=""
  for var in ${routing_vars}; do
    if printenv "${var}" >/dev/null; then
      leaked="${leaked} ${var}"
    fi
  done
  if [[ -n "${leaked}" ]]; then
    ui_row "routing" warn "ignoring inherited env:${leaked}" "this shell still routes elsewhere; select with attn instance-env"
  fi
  # shellcheck disable=SC2086 # the unset flags are a word list by construction
  run_daemon_ensure env ${select_unset} ATTN_INSTANCE="${instance}" "${app_binary}" daemon ensure
  # Install time is the only moment the worktree behind an instance is known
  # for certain, so record it here for cleanup tooling to read back.
  "${attn}" instance set-origin "${instance}" --worktree "${worktree}" >/dev/null || true
else
  run_daemon_ensure "${app_binary}" daemon ensure
fi

ui_row "app" dim "${app_bundle}"
