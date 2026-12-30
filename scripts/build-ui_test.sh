#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
lib="$root/scripts/lib/build-ui.sh"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-build-ui-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT

unset NO_COLOR CLICOLOR CLICOLOR_FORCE ATTN_COLOR V UI_FD

mkdir -p "$work/bin" "$work/subdir"
cat >"$work/bin/tput" <<'SH'
#!/usr/bin/env bash
echo "tput must not be invoked by build-ui.sh" >&2
exit 99
SH
cat >"$work/bin/codesign" <<'SH'
#!/usr/bin/env bash
echo "$*: replacing existing signature" >&2
exit "${FAKE_CODESIGN_EXIT:-0}"
SH
chmod +x "$work/bin/tput" "$work/bin/codesign"
export PATH="$work/bin:$PATH"

run_with_pty() {
  local fd_mode="$1" out_file="$2" err_file="$3"
  shift 3
  python3 - "$fd_mode" "$out_file" "$err_file" "$@" <<'PY'
import errno, os, pty, select, subprocess, sys
fd_mode, out_path, err_path, *cmd = sys.argv[1:]
master, slave = pty.openpty()
if fd_mode == "stdout":
    with open(err_path, "wb") as err_f:
        proc = subprocess.Popen(cmd, stdout=slave, stderr=err_f)
elif fd_mode == "stdio":
    with open(err_path, "wb") as err_f:
        proc = subprocess.Popen(cmd, stdin=slave, stdout=slave, stderr=err_f)
else:
    with open(out_path, "wb") as out_f:
        proc = subprocess.Popen(cmd, stdout=out_f, stderr=slave)
os.close(slave)
chunks = []
while True:
    r, _, _ = select.select([master], [], [], 0.05)
    if master in r:
        try:
            data = os.read(master, 4096)
        except OSError as e:
            if e.errno == errno.EIO:
                break
            raise
        if not data:
            break
        chunks.append(data)
    elif proc.poll() is not None:
        while select.select([master], [], [], 0)[0]:
            try:
                data = os.read(master, 4096)
            except OSError as e:
                if e.errno == errno.EIO:
                    break
                raise
            if not data:
                break
            chunks.append(data)
        break
os.close(master)
rc = proc.wait()
target = out_path if fd_mode in ("stdout", "stdio") else err_path
with open(target, "wb") as f:
    f.write(b"".join(chunks))
sys.exit(rc)
PY
}

bash_under_test="${BASH:-bash}"

# Works cleanly with set -u and without set -u under the active bash (including /bin/bash 3.2).
"$bash_under_test" -euo pipefail -c "source '$lib'; ui_section 'Title' '(sub)'; ui_row 'attnd' ok_bold 'kiln cache' '(lynx) · 15s'; ui_row 'attn' dim 'cached'" >"$work/nounset.out" 2>"$work/nounset.err"
[[ ! -s "$work/nounset.err" ]] || { cat "$work/nounset.err"; exit 1; }
"$bash_under_test" -eo pipefail -c "source '$lib'; ui_section 'Title'; ui_row 'bundle' dim 'native/target/staged/attn.app'" >"$work/plainset.out" 2>"$work/plainset.err"
[[ ! -s "$work/plainset.err" ]] || { cat "$work/plainset.err"; exit 1; }

# Color policy on a real PTY (fd 1 and fd 2) and under opt-outs.
run_with_pty stdout "$work/pty.out" "$work/pty.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_color_enabled 1 && ui_section 'Building attn 0.20.0' '(default)' && ui_row 'attnd' ok_bold 'kiln cache' '(lynx) · 15s' && ui_row 'linux/amd64' ok 'cached for outposts' '9s' && ui_row 'warn-step' warn 'ad-hoc fallback' 'log: a.log' && ui_row 'err-step' err 'failed' '(exit 101)'"
grep -qF $'\033[1;36mBuilding attn 0.20.0\033[0m \033[2m(default)\033[0m' "$work/pty.out" || { cat "$work/pty.out"; exit 1; }
grep -qF $'  attnd              \033[1;32mkiln cache\033[0m \033[2m(lynx) · 15s\033[0m' "$work/pty.out" || { cat "$work/pty.out"; exit 1; }
grep -qF $'  linux/amd64        \033[32mcached for outposts\033[0m \033[2m· 9s\033[0m' "$work/pty.out" || { cat "$work/pty.out"; exit 1; }
grep -qF $'  warn-step          \033[1;33mad-hoc fallback\033[0m \033[2m· log: a.log\033[0m' "$work/pty.out" || { cat "$work/pty.out"; exit 1; }
grep -qF $'  err-step           \033[1;31mfailed\033[0m \033[2m(exit 101)\033[0m' "$work/pty.out" || { cat "$work/pty.out"; exit 1; }

run_with_pty stderr "$work/pty2.out" "$work/pty2.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; UI_FD=2; ui_color_enabled 2 && ui_row 'attn-app' active 'compiling locally…'; printf '/store/attn-app\n'"
[[ "$(cat "$work/pty2.out")" == '/store/attn-app' ]] || { echo "stdout polluted under UI_FD=2: $(cat "$work/pty2.out")" >&2; exit 1; }
grep -qF $'  attn-app           \033[36mcompiling locally…\033[0m' "$work/pty2.err" || { cat "$work/pty2.err"; exit 1; }

# Empty NO_COLOR still enables color on a PTY.
run_with_pty stdout "$work/empty-nocolor.out" "$work/empty-nocolor.err" \
  env -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR NO_COLOR= TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_color_enabled 1 && ui_row 'attn' dim 'cached'"
grep -qF $'\033[2mcached\033[0m' "$work/empty-nocolor.out" || { cat "$work/empty-nocolor.out"; exit 1; }

# Opt-outs disable color on a PTY: NO_COLOR=1, CLICOLOR=0, ATTN_COLOR=never, TERM=dumb.
for env_spec in "NO_COLOR=1" "CLICOLOR=0" "ATTN_COLOR=never" "TERM=dumb"; do
  run_with_pty stdout "$work/optout.out" "$work/optout.err" \
    env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color "$env_spec" \
    "$bash_under_test" -euo pipefail -c "source '$lib'; ! ui_color_enabled 1; ui_section 'Checking rust'; ui_row 'rustfmt' ok 'ok' '1s'"
  ! grep -q $'\033\\[' "$work/optout.out" || { echo "$env_spec emitted ANSI codes: $(cat "$work/optout.out")" >&2; exit 1; }
  grep -qF '  rustfmt            ok · 1s' "$work/optout.out" || { cat "$work/optout.out"; exit 1; }
done

# Non-TTY pipe disables color by default; CLICOLOR_FORCE=1 and ATTN_COLOR=always force color on;
# NO_COLOR=1 overrides CLICOLOR_FORCE=1 while ATTN_COLOR=always wins explicitly.
env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ! ui_color_enabled 1; ui_row 'attn-module-check' ok_bold 'kiln cache' '(ai-sandbox) · 2s'" >"$work/pipe.out"
! grep -q $'\033\\[' "$work/pipe.out" || { cat "$work/pipe.out"; exit 1; }
grep -qxF '  attn-module-check  kiln cache (ai-sandbox) · 2s' "$work/pipe.out" || { cat "$work/pipe.out"; exit 1; }

env -u NO_COLOR -u CLICOLOR -u ATTN_COLOR CLICOLOR_FORCE=1 TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_color_enabled 1 && ui_row 'attn' dim 'cached'" >"$work/force1.out"
grep -qF $'\033[2mcached\033[0m' "$work/force1.out" || { cat "$work/force1.out"; exit 1; }

env -u ATTN_COLOR NO_COLOR=1 CLICOLOR_FORCE=1 TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ! ui_color_enabled 1" >/dev/null

env -u NO_COLOR -u ATTN_COLOR CLICOLOR_FORCE=0 TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ! ui_color_enabled 1" >/dev/null

env NO_COLOR=1 ATTN_COLOR=always TERM=dumb \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_color_enabled 1 && ui_row 'attn' ok 'ok' '0s'" >"$work/force2.out"
grep -qF $'\033[32mok\033[0m' "$work/force2.out" || { cat "$work/force2.out"; exit 1; }

# ui_live updates in place on a PTY, closes with newline on ui_live_end, and is a no-op on pipe or NO_COLOR.
run_with_pty stderr "$work/live.out" "$work/live.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; UI_FD=2; ui_live 'attnd' 'fetching from lynx…'; ui_row 'attnd' ok_bold 'kiln cache' '(lynx) · 4s'"
grep -qF $'\r\033[K  attnd              \033[36mfetching from lynx…\033[0m\r\033[K  attnd              \033[1;32mkiln cache\033[0m \033[2m(lynx) · 4s\033[0m' "$work/live.err" || { cat -v "$work/live.err"; exit 1; }

run_with_pty stderr "$work/live-end.out" "$work/live-end.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; UI_FD=2; ui_live 'attnd' 'building on oma…'; ui_live_end; printf 'warning: check\n' >&2; ui_row 'attnd' err 'failed' '(exit 101)'"
tr -d '\r' < "$work/live-end.err" > "$work/live-end.lines"
grep -qxF $'\033[K  attnd              \033[36mbuilding on oma…\033[0m' "$work/live-end.lines" || { cat -v "$work/live-end.lines"; exit 1; }
grep -qxF 'warning: check' "$work/live-end.lines" || { cat -v "$work/live-end.lines"; exit 1; }
grep -qxF $'  attnd              \033[1;31mfailed\033[0m \033[2m(exit 101)\033[0m' "$work/live-end.lines" || { cat -v "$work/live-end.lines"; exit 1; }

env ATTN_COLOR=always \
  "$bash_under_test" -euo pipefail -c "source '$lib'; UI_FD=2; ui_live 'attnd' 'fetching from lynx…'" 2>"$work/live-pipe.err"
[[ ! -s "$work/live-pipe.err" ]] || { echo "ui_live wrote on a pipe: $(cat -v "$work/live-pipe.err")" >&2; exit 1; }

run_with_pty stderr "$work/live-nc.out" "$work/live-nc.err" \
  env NO_COLOR=1 TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; UI_FD=2; ui_live 'attnd' 'fetching from lynx…'"
[[ ! -s "$work/live-nc.err" ]] || { echo "ui_live wrote under NO_COLOR=1: $(cat -v "$work/live-nc.err")" >&2; exit 1; }

# ui_quiet and ui_quiet_in: silent on success (V=0), full output + red failed on failure, verbose on V=1.
"$bash_under_test" -euo pipefail -c "source '$lib'; ui_quiet 'fast-check' bash -c 'echo stdout-noise; echo stderr-noise >&2'" >"$work/q-ok.out" 2>"$work/q-ok.err"
[[ ! -s "$work/q-ok.err" ]] || { cat "$work/q-ok.err"; exit 1; }
! grep -q 'noise' "$work/q-ok.out" || { cat "$work/q-ok.out"; exit 1; }
grep -qE '^  fast-check         ok · [0-9]+s$' "$work/q-ok.out" || { cat "$work/q-ok.out"; exit 1; }

rc=0
"$bash_under_test" -euo pipefail -c "source '$lib'; ui_quiet 'broken-check' bash -c 'echo detail-out; echo error: detail-err >&2; exit 42'" >"$work/q-fail.out" 2>"$work/q-fail.err" || rc=$?
[[ "$rc" -eq 42 ]] || { echo "ui_quiet returned $rc, want 42" >&2; exit 1; }
grep -qF 'detail-out' "$work/q-fail.err" && grep -qF 'error: detail-err' "$work/q-fail.err" || { cat "$work/q-fail.err"; exit 1; }
grep -qxF '  broken-check       failed (exit 42)' "$work/q-fail.out" || { cat "$work/q-fail.out"; exit 1; }

V=1 "$bash_under_test" -euo pipefail -c "source '$lib'; ui_quiet 'verbose-check' bash -c 'echo verbose-out; echo verbose-err >&2'" >"$work/q-v.out" 2>"$work/q-v.err"
grep -qF 'verbose-out' "$work/q-v.out" && grep -qF 'verbose-err' "$work/q-v.err" || { cat "$work/q-v.out" "$work/q-v.err"; exit 1; }

"$bash_under_test" -euo pipefail -c "source '$lib'; before=\"\$PWD\"; ui_quiet_in '$work/subdir' 'in-dir' bash -c '[[ \"\$(pwd -P)\" == \"$work/subdir\" ]]'; [[ \"\$PWD\" == \"\$before\" ]]" >"$work/qin.out" 2>"$work/qin.err"
grep -qE '^  in-dir             ok · [0-9]+s$' "$work/qin.out" || { cat "$work/qin.out"; exit 1; }

# ui_quiet detaches stdin from the terminal at V=0 so interactive prompts cannot hang unseen;
# V=1 and ui_stream keep stdin on the terminal because prompts are visible.
run_with_pty stdio "$work/q-stdin.out" "$work/q-stdin.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_quiet 'no-tty-stdin' bash -c 'if [[ -t 0 ]]; then echo tty; else echo notty; fi > \"$work/q-stdin.state\"'"
[[ "$(cat "$work/q-stdin.state")" == "notty" ]] || { echo "ui_quiet left stdin on TTY: $(cat "$work/q-stdin.state")" >&2; exit 1; }

run_with_pty stdio "$work/qv-stdin.out" "$work/qv-stdin.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR V=1 TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_quiet 'v1-tty-stdin' bash -c 'if [[ -t 0 ]]; then echo tty; else echo notty; fi > \"$work/qv-stdin.state\"'"
[[ "$(cat "$work/qv-stdin.state")" == "tty" ]] || { echo "ui_quiet V=1 detached stdin from TTY: $(cat "$work/qv-stdin.state")" >&2; exit 1; }

run_with_pty stdio "$work/stream-stdin.out" "$work/stream-stdin.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_stream 'stream-tty-stdin' bash -c 'if [[ -t 0 ]]; then echo tty; else echo notty; fi > \"$work/stream-stdin.state\"'"
[[ "$(cat "$work/stream-stdin.state")" == "tty" ]] || { echo "ui_stream detached stdin from TTY: $(cat "$work/stream-stdin.state")" >&2; exit 1; }

# ui_stream and ui_stream_in: stay attached to stdout/stderr/TTY and print aligned ok/failed rows.
run_with_pty stdout "$work/stream-ok.out" "$work/stream-ok.err" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  "$bash_under_test" -euo pipefail -c "source '$lib'; ui_stream 'clippy' bash -c '[[ -t 1 ]] && echo live-progress; echo stderr-progress >&2'"
grep -qF 'live-progress' "$work/stream-ok.out" || { cat "$work/stream-ok.out"; exit 1; }
grep -qF 'stderr-progress' "$work/stream-ok.err" || { cat "$work/stream-ok.err"; exit 1; }
grep -qE $'  clippy             \033\\[32mok\033\\[0m \033\\[2m· [0-9]+s\033\\[0m' "$work/stream-ok.out" || { cat -v "$work/stream-ok.out"; exit 1; }

rc=0
"$bash_under_test" -euo pipefail -c "source '$lib'; before=\"\$PWD\"; rc=0; ui_stream_in '$work/subdir' 'stream-fail' bash -c '[[ \"\$(pwd -P)\" == \"$work/subdir\" ]] && { echo diag-line >&2; exit 101; }' || rc=\$?; [[ \"\$PWD\" == \"\$before\" ]] || exit 98; exit \"\$rc\"" >"$work/stream-fail.out" 2>"$work/stream-fail.err" || rc=$?
[[ "$rc" -eq 101 ]] || { echo "ui_stream_in returned $rc, want 101" >&2; exit 1; }
grep -qF 'diag-line' "$work/stream-fail.err" || { cat "$work/stream-fail.err"; exit 1; }
grep -qxF '  stream-fail        failed (exit 101)' "$work/stream-fail.out" || { cat "$work/stream-fail.out"; exit 1; }

# ui_codesign: silent on success (V=0), dumps stderr on failure, verbose on V=1.
"$bash_under_test" -euo pipefail -c "source '$lib'; ui_codesign --force --sign - dummy.app" >"$work/cs-ok.out" 2>"$work/cs-ok.err"
[[ ! -s "$work/cs-ok.out" && ! -s "$work/cs-ok.err" ]] || { cat "$work/cs-ok.out" "$work/cs-ok.err"; exit 1; }

rc=0
FAKE_CODESIGN_EXIT=7 "$bash_under_test" -euo pipefail -c "source '$lib'; ui_codesign --force --sign - dummy.app" >"$work/cs-fail.out" 2>"$work/cs-fail.err" || rc=$?
[[ "$rc" -eq 7 ]] || { echo "ui_codesign returned $rc, want 7" >&2; exit 1; }
[[ ! -s "$work/cs-fail.out" ]] || { cat "$work/cs-fail.out"; exit 1; }
grep -qF 'replacing existing signature' "$work/cs-fail.err" || { cat "$work/cs-fail.err"; exit 1; }

V=1 "$bash_under_test" -euo pipefail -c "source '$lib'; ui_codesign --force --sign - dummy.app" >"$work/cs-v.out" 2>"$work/cs-v.err"
grep -qF 'replacing existing signature' "$work/cs-v.err" || { cat "$work/cs-v.err"; exit 1; }

echo "build-ui ($bash_under_test): OK"
