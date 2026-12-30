#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-makefile-ui-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT

unset NO_COLOR CLICOLOR CLICOLOR_FORCE ATTN_COLOR V UI_FD ATTN_MAKE_UI
unset MAKEFLAGS MFLAGS MAKELEVEL GNUMAKEFLAGS MAKEOVERRIDES SCRIPT_TESTS

run_with_pty() {
  local out_file="$1"
  shift
  python3 - "$out_file" "$@" <<'PY'
import errno, os, pty, select, subprocess, sys
out_path, *cmd = sys.argv[1:]
master, slave = pty.openpty()
proc = subprocess.Popen(cmd, stdout=slave, stderr=slave)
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
with open(out_path, "wb") as f:
    f.write(b"".join(chunks))
sys.exit(rc)
PY
}

# Build one isolated workspace holding the real Makefile and build-ui.sh plus fast stub tools.
mkdir -p "$work/repo/scripts/lib" "$work/repo/cli" "$work/bin"
cp "$root/Makefile" "$work/repo/Makefile"
cp "$root/go-cgo-cflags" "$work/repo/go-cgo-cflags"
cp "$root/scripts/lib/build-ui.sh" "$work/repo/scripts/lib/build-ui.sh"

cat >"$work/repo/scripts/check-home-gateway-compat" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
echo "stub-compat-stdout (base=${HOME_GATEWAY_COMPAT_BASE:-unset})"
if [[ "${FAKE_COMPAT_FAIL:-0}" == 1 ]]; then
  echo "error: stub compat failure for ${HOME_GATEWAY_COMPAT_BASE:-unset}" >&2
  exit 2
fi
SH
cat >"$work/bin/rustup" <<'SH'
#!/usr/bin/env bash
exit 0
SH
cat >"$work/repo/cli/Cargo.toml" <<'TOML'
[package]
name = "stub-cli"
version = "0.0.0"

[lints]
workspace = true
TOML
cat >"$work/bin/cargo" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
  metadata)
    printf '{"packages":[{"manifest_path":"%s/Cargo.toml"}]}\n' "$PWD"
    ;;
  fmt)
    echo "fmt-noisy-line"
    if [[ "${FAKE_FMT_FAIL:-0}" == 1 ]]; then
      echo "Diff in cli/src/main.rs at line 1:" >&2
      exit 1
    fi
    ;;
  clippy)
    if [[ -t 1 && -t 2 ]]; then
      printf '\033[1;32m    Checking\033[0m stub-cli (tty=yes)\n' >&2
    else
      printf '    Checking stub-cli (tty=no)\n' >&2
    fi
    if [[ "${FAKE_CLIPPY_FAIL:-0}" == 1 ]]; then
      printf '\033[1;31merror[E0425]\033[0m: cannot find value `missing_sym`\n' >&2
      exit 101
    fi
    ;;
  *)
    echo "unexpected fake cargo invocation: $*" >&2
    exit 99
    ;;
esac
SH
chmod +x "$work/repo/scripts/check-home-gateway-compat" "$work/bin/rustup" "$work/bin/cargo"

# 1. ui_quiet target (check-home-gateway-compat): V=0 PTY color, NO_COLOR=1, pipe, V=1 echoes, and failure diagnostics.
run_with_pty "$work/compat-v0.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color \
  make -C "$work/repo" check-home-gateway-compat HOME_GATEWAY_COMPAT_BASE=HEAD
grep -qF $'\033[1;36mChecking home gateway compat\033[0m \033[2m(base HEAD)\033[0m' "$work/compat-v0.out" || { cat -v "$work/compat-v0.out"; exit 1; }
grep -qE $'  compat             \033\\[32mok\033\\[0m \033\\[2m· [0-9]+s\033\\[0m' "$work/compat-v0.out" || { cat -v "$work/compat-v0.out"; exit 1; }
! grep -qF 'scripts/check-home-gateway-compat' "$work/compat-v0.out" || { echo "V=0 leaked command echo"; cat -v "$work/compat-v0.out"; exit 1; }
! grep -qF 'stub-compat-stdout' "$work/compat-v0.out" || { echo "V=0 leaked quiet success stdout"; cat -v "$work/compat-v0.out"; exit 1; }

run_with_pty "$work/compat-nocolor.out" \
  env -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V NO_COLOR=1 TERM=xterm-256color \
  make -C "$work/repo" check-home-gateway-compat HOME_GATEWAY_COMPAT_BASE=HEAD
! grep -q $'\033\\[' "$work/compat-nocolor.out" || { echo "NO_COLOR=1 emitted ANSI codes"; cat -v "$work/compat-nocolor.out"; exit 1; }
grep -qF 'Checking home gateway compat (base HEAD)' "$work/compat-nocolor.out" || { cat "$work/compat-nocolor.out"; exit 1; }
grep -qE '  compat             ok · [0-9]+s' "$work/compat-nocolor.out" || { cat "$work/compat-nocolor.out"; exit 1; }

env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color \
  make -C "$work/repo" check-home-gateway-compat HOME_GATEWAY_COMPAT_BASE=HEAD >"$work/compat-pipe.out" 2>&1
! grep -q $'\033\\[' "$work/compat-pipe.out" || { echo "pipe emitted ANSI codes"; cat -v "$work/compat-pipe.out"; exit 1; }
grep -qE '^  compat             ok · [0-9]+s$' "$work/compat-pipe.out" || { cat "$work/compat-pipe.out"; exit 1; }

run_with_pty "$work/compat-v1.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color \
  make -C "$work/repo" V=1 check-home-gateway-compat HOME_GATEWAY_COMPAT_BASE=HEAD
grep -qF 'scripts/check-home-gateway-compat' "$work/compat-v1.out" || { echo "V=1 did not echo command"; cat "$work/compat-v1.out"; exit 1; }
grep -qF 'stub-compat-stdout (base=HEAD)' "$work/compat-v1.out" || { echo "V=1 did not stream tool output"; cat "$work/compat-v1.out"; exit 1; }

rc=0
run_with_pty "$work/compat-fail.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color FAKE_COMPAT_FAIL=1 \
  make -C "$work/repo" check-home-gateway-compat HOME_GATEWAY_COMPAT_BASE=bad-ref || rc=$?
[[ "$rc" -ne 0 ]] || { echo "expected failure for FAKE_COMPAT_FAIL=1" >&2; exit 1; }
grep -qF 'error: stub compat failure for bad-ref' "$work/compat-fail.out" || { echo "failure lost raw diagnostic"; cat -v "$work/compat-fail.out"; exit 1; }
grep -qF $'  compat             \033[1;31mfailed\033[0m \033[2m(exit 2)\033[0m' "$work/compat-fail.out" || { cat -v "$work/compat-fail.out"; exit 1; }

# 2. test-scripts: colored ✓ per passing script, sorted alignment, V=1 echoes + full output, and red ✗ + full log on failure.
cat >"$work/repo/scripts/alpha_test.sh" <<'SH'
#!/usr/bin/env bash
echo "alpha-passing-noise"
SH
cat >"$work/repo/scripts/beta_test.sh" <<'SH'
#!/usr/bin/env bash
echo "beta-passing-noise"
SH
cat >"$work/repo/scripts/failing_test.sh" <<'SH'
#!/usr/bin/env bash
echo "failing-stdout-context"
echo "error: synthetic script failure" >&2
exit 42
SH
chmod +x "$work/repo/scripts/alpha_test.sh" "$work/repo/scripts/beta_test.sh" "$work/repo/scripts/failing_test.sh"

run_with_pty "$work/scripts-v0.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color PATH="$work/bin:$PATH" \
  make -C "$work/repo" test-scripts SCRIPT_TESTS="scripts/alpha_test.sh scripts/beta_test.sh"
grep -qF $'\033[1;36mTesting scripts\033[0m \033[2m(2)\033[0m' "$work/scripts-v0.out" || { cat -v "$work/scripts-v0.out"; exit 1; }
grep -qE $'  \033\\[32m✓\033\\[0m alpha_test\.sh             \033\\[2m· [0-9]+s\033\\[0m' "$work/scripts-v0.out" || { cat -v "$work/scripts-v0.out"; exit 1; }
grep -qE $'  \033\\[32m✓\033\\[0m beta_test\.sh              \033\\[2m· [0-9]+s\033\\[0m' "$work/scripts-v0.out" || { cat -v "$work/scripts-v0.out"; exit 1; }
! grep -qF 'alpha-passing-noise' "$work/scripts-v0.out" || { echo "V=0 leaked passing script log"; cat -v "$work/scripts-v0.out"; exit 1; }

run_with_pty "$work/scripts-nocolor.out" \
  env -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V NO_COLOR=1 TERM=xterm-256color PATH="$work/bin:$PATH" \
  make -C "$work/repo" test-scripts SCRIPT_TESTS="scripts/alpha_test.sh"
! grep -q $'\033\\[' "$work/scripts-nocolor.out" || { echo "NO_COLOR=1 emitted ANSI codes"; cat -v "$work/scripts-nocolor.out"; exit 1; }
grep -qF 'Testing scripts (1)' "$work/scripts-nocolor.out" || { cat "$work/scripts-nocolor.out"; exit 1; }
grep -qE '  ✓ alpha_test\.sh             · [0-9]+s' "$work/scripts-nocolor.out" || { cat "$work/scripts-nocolor.out"; exit 1; }

run_with_pty "$work/scripts-v1.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color PATH="$work/bin:$PATH" \
  make -C "$work/repo" V=1 test-scripts SCRIPT_TESTS="scripts/alpha_test.sh"
grep -qF 'rustup --quiet toolchain install --no-self-update' "$work/scripts-v1.out" || { echo "V=1 did not echo recipe"; cat "$work/scripts-v1.out"; exit 1; }
grep -qF 'alpha-passing-noise' "$work/scripts-v1.out" || { echo "V=1 did not print passing script log"; cat "$work/scripts-v1.out"; exit 1; }

rc=0
run_with_pty "$work/scripts-fail.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color PATH="$work/bin:$PATH" \
  make -C "$work/repo" test-scripts SCRIPT_TESTS="scripts/alpha_test.sh scripts/failing_test.sh" || rc=$?
[[ "$rc" -ne 0 ]] || { echo "expected failure for failing_test.sh" >&2; exit 1; }
grep -qF 'failing-stdout-context' "$work/scripts-fail.out" || { echo "missing failing script stdout"; cat -v "$work/scripts-fail.out"; exit 1; }
grep -qF 'error: synthetic script failure' "$work/scripts-fail.out" || { echo "missing failing script stderr"; cat -v "$work/scripts-fail.out"; exit 1; }
grep -qE $'  \033\\[1;31m✗\033\\[0m failing_test\.sh           \033\\[2m\\(exit 42\\) · [0-9]+s\033\\[0m' "$work/scripts-fail.out" || { cat -v "$work/scripts-fail.out"; exit 1; }

# 3. Streaming tool target (check-cli): cargo clippy stays attached to the TTY,
#    rustfmt stays quiet on success and dumps full output on failure, and V=1 echoes commands.
run_with_pty "$work/cli-ok.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color PATH="$work/bin:$PATH" \
  make -C "$work/repo" check-cli
grep -qF $'\033[1;36mChecking cli\033[0m' "$work/cli-ok.out" || { cat -v "$work/cli-ok.out"; exit 1; }
grep -qE $'  workspace-lints    \033\\[32mok\033\\[0m \033\\[2m· [0-9]+s\033\\[0m' "$work/cli-ok.out" || { cat -v "$work/cli-ok.out"; exit 1; }
grep -qE $'  rustfmt            \033\\[32mok\033\\[0m \033\\[2m· [0-9]+s\033\\[0m' "$work/cli-ok.out" || { cat -v "$work/cli-ok.out"; exit 1; }
! grep -qF 'fmt-noisy-line' "$work/cli-ok.out" || { echo "rustfmt leaked success noise at V=0"; cat -v "$work/cli-ok.out"; exit 1; }
grep -qF $'\033[1;32m    Checking\033[0m stub-cli (tty=yes)' "$work/cli-ok.out" || { echo "cargo clippy did not receive a live TTY"; cat -v "$work/cli-ok.out"; exit 1; }
grep -qE $'  clippy             \033\\[32mok\033\\[0m \033\\[2m· [0-9]+s\033\\[0m' "$work/cli-ok.out" || { cat -v "$work/cli-ok.out"; exit 1; }

rc=0
run_with_pty "$work/cli-fmt-fail.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color PATH="$work/bin:$PATH" FAKE_FMT_FAIL=1 \
  make -C "$work/repo" check-cli || rc=$?
[[ "$rc" -ne 0 ]] || { echo "expected rustfmt failure" >&2; exit 1; }
grep -qF 'Diff in cli/src/main.rs at line 1:' "$work/cli-fmt-fail.out" || { cat -v "$work/cli-fmt-fail.out"; exit 1; }
grep -qF $'  rustfmt            \033[1;31mfailed\033[0m \033[2m(exit 1)\033[0m' "$work/cli-fmt-fail.out" || { cat -v "$work/cli-fmt-fail.out"; exit 1; }

rc=0
run_with_pty "$work/cli-clippy-fail.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR -u V TERM=xterm-256color PATH="$work/bin:$PATH" FAKE_CLIPPY_FAIL=1 \
  make -C "$work/repo" check-cli || rc=$?
[[ "$rc" -ne 0 ]] || { echo "expected clippy failure" >&2; exit 1; }
grep -qF $'\033[1;31merror[E0425]\033[0m: cannot find value `missing_sym`' "$work/cli-clippy-fail.out" || { cat -v "$work/cli-clippy-fail.out"; exit 1; }
grep -qF $'  clippy             \033[1;31mfailed\033[0m \033[2m(exit 101)\033[0m' "$work/cli-clippy-fail.out" || { cat -v "$work/cli-clippy-fail.out"; exit 1; }

run_with_pty "$work/cli-v1.out" \
  env -u NO_COLOR -u CLICOLOR -u CLICOLOR_FORCE -u ATTN_COLOR TERM=xterm-256color PATH="$work/bin:$PATH" \
  make -C "$work/repo" V=1 check-cli
grep -qF 'cargo fmt --all -- --check' "$work/cli-v1.out" || { echo "V=1 did not echo rustfmt command"; cat "$work/cli-v1.out"; exit 1; }
grep -qF 'fmt-noisy-line' "$work/cli-v1.out" || { echo "V=1 did not stream rustfmt output"; cat "$work/cli-v1.out"; exit 1; }
grep -qF 'cargo clippy --locked --all-targets -- -D warnings' "$work/cli-v1.out" || { echo "V=1 did not echo clippy command"; cat "$work/cli-v1.out"; exit 1; }

echo "makefile-ui: OK"
