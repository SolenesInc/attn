#!/usr/bin/env bash
# Tests for scripts/vm: agents sharing one checkout and one VM keep their
# instances apart, and one agent finishing leaves the others untouched.
# Run: bash scripts/vm_test.sh
#
# macvm is fake: the guest is a directory, and each call's holder is FAKE_HOLDER.
set -uo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
sandbox="$(mktemp -d "${TMPDIR:-/tmp}/vm-test.XXXXXX")"
trap 'rm -rf "$sandbox"' EXIT

pass=0
fail=0

expect() {
  local label="$1"
  shift
  if "$@"; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    echo "FAIL: $label"
  fi
}
absent() { ! [ -e "$1" ]; }
differ() { [ "$1" != "$2" ]; }
same() { [ "$1" = "$2" ]; }
says() { grep -qF "$2" <<<"$1"; }

checkout="$sandbox/attn--shared"
guest="$sandbox/guest"
mkdir -p "$sandbox/bin" "$checkout/scripts" "$checkout/app/node_modules/ws" "$guest"
cp "$script_dir/vm" "$script_dir/source-fingerprint.sh" "$checkout/scripts/"
mkdir -p "$checkout/native/src"
printf 'fn main() {}\n' >"$checkout/native/src/main.rs"
printf 'node_modules/\ntarget/\n' >"$checkout/.gitignore"
git -C "$checkout" init -q
git -C "$checkout" add .
git -C "$checkout" -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -qm baseline

cat >"$sandbox/bin/attn" <<'FAKE'
#!/usr/bin/env bash
echo 9000
FAKE

cat >"$sandbox/bin/make" <<'FAKE'
#!/usr/bin/env bash
for arg in "$@"; do
  case "$arg" in
  INSTANCE=*) instance="${arg#INSTANCE=}" ;;
  esac
done
resources="native/target/staged/attn-$instance.app/Contents/Resources"
mkdir -p "$resources"
printf '{"sourceFingerprint":"%s","wsPort":"%s"}\n' "$(bash scripts/source-fingerprint.sh --app native)" "${FAKE_BUILD_PORT:-9001}" >"$resources/build-identity.json"
echo "$instance" >>"$FAKE_BUILDS"
FAKE

cat >"$checkout/scripts/macvm" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
guest_run() {
  cd "$FAKE_GUEST"
  case "$1" in
  osascript)
    name="${3#quit app \"}"
    rm -f "running/${name%\"}"
    ;;
  open)
    mkdir -p running
    name="$(basename "${@: -1}")"
    touch "running/${name%.app}"
    ;;
  env) echo '{"frontendReady": true}' ;;
  /Users/admin/*) rm -rf ".attn-$4" ;;
  *) "$@" ;;
  esac
}
case "$1" in
holder) echo "$FAKE_HOLDER" ;;
up)
  touch "$FAKE_GUEST/.claim-$FAKE_HOLDER"
  echo macvm-1
  ;;
down) rm -f "$FAKE_GUEST/.claim-$FAKE_HOLDER" ;;
exec)
  shift
  [ -e "$FAKE_GUEST/.claim-$FAKE_HOLDER" ] || exit 1
  guest_run "$@"
  ;;
push) mkdir -p "$FAKE_GUEST/$2" ;;
install-app)
  [ -z "${FAKE_INSTALL_FAILS:-}" ] || exit 1
  name="$(basename "$2")"
  instance="${name#attn-}"
  mkdir -p "$FAKE_GUEST/Applications" "$FAKE_GUEST/.attn-${instance%.app}"
  rm -rf "$FAKE_GUEST/Applications/$name"
  cp -R "$2" "$FAKE_GUEST/Applications/$name"
  ;;
*) exit 2 ;;
esac
FAKE
chmod +x "$sandbox/bin/"* "$checkout/scripts/macvm"
export PATH="$sandbox/bin:$PATH" FAKE_GUEST="$guest" FAKE_BUILDS="$sandbox/builds"

as() {
  local who="$1"
  shift
  FAKE_HOLDER="$who" bash "$checkout/scripts/vm" "$@" 2>&1
}
instance_from() { sed -n 's/.*scripts\/vm down --instance //p' <<<"$1"; }
live() { [ -e "$guest/running/attn-$1" ] && [ -d "$guest/.attn-$1" ] && [ -d "$guest/Applications/attn-$1.app" ]; }
gone() { ! [ -e "$guest/running/attn-$1" ] && ! [ -e "$guest/.attn-$1" ] && ! [ -e "$guest/Applications/attn-$1.app" ]; }

# Two agents, one checkout, the default name.
out_a="$(as attn-a up)"
out_b="$(as attn-b up)"
a="$(instance_from "$out_a")"
b="$(instance_from "$out_b")"
expect "agent A gets an instance" differ "$a" ""
expect "agents sharing a checkout get different default instances" differ "$a" "$b"
expect "A's default name is within attn's 16 characters" [ "${#a}" -le 16 ]
expect "A's default stays the same across calls" same "$a" "$(instance_from "$(as attn-a up)")"
expect "A can drive its own instance" says "$(as attn-a drive ping)" frontendReady

as attn-a down >/dev/null
expect "A's finish cleans A's instance" gone "$a"
expect "A's finish leaves B's app and data" live "$b"
expect "B still drives its instance after A finished" says "$(as attn-b drive ping)" frontendReady
as attn-b down >/dev/null
expect "B's finish cleans B's instance" gone "$b"

# Two agents naming the same instance.
as attn-a up --instance shared >/dev/null
out="$(as attn-b up --instance shared)"
status=$?
expect "a taken name fails up" [ "$status" -ne 0 ]
expect "the refusal names the owner" says "$out" "belongs to attn-a"
expect "a refused up leaves the owner's app and data" live shared
out="$(as attn-b drive --instance shared ping)"
status=$?
expect "another agent cannot drive a taken name" [ "$status" -ne 0 ]
expect "the drive refusal names the owner" says "$out" "attn-a"
as attn-b down --instance shared >/dev/null
expect "another agent's down leaves the owner's app and data" live shared
expect "another agent's down releases its VM claim" absent "$guest/.claim-attn-b"
expect "the owner still drives after that" says "$(as attn-a drive --instance shared ping)" frontendReady
as attn-a down --instance shared >/dev/null
expect "the owner's down cleans the name" gone shared
as attn-b up --instance shared >/dev/null
expect "a released name can be taken by another agent" live shared
as attn-b down --instance shared >/dev/null

# A failed start is still the starter's to clean up.
FAKE_INSTALL_FAILS=1 as attn-a up --instance failed >/dev/null
status=$?
expect "a failed install fails up" [ "$status" -ne 0 ]
out="$(as attn-b up --instance failed)"
expect "a failed start still holds its name" says "$out" "belongs to attn-a"
as attn-b down --instance failed >/dev/null
as attn-a down --instance failed >/dev/null
as attn-b up --instance failed >/dev/null
expect "the starter's down frees the name" live failed
as attn-b down --instance failed >/dev/null

# An instance from a script that wrote no owner link, still held by its agent.
start_unowned() {
  touch "$guest/.claim-$1"
  mkdir -p "$guest/.attn-$2" "$guest/Applications/attn-$2.app" "$guest/running"
  touch "$guest/running/attn-$2"
}

start_unowned attn-earlier earlier
out="$(as attn-b up --instance earlier)"
status=$?
expect "up on an unowned instance fails" [ "$status" -ne 0 ]
expect "the refusal says how its owner takes it" says "$out" "scripts/vm adopt --instance earlier"
expect "a refused up leaves the unowned app and data" live earlier
out="$(as attn-b down --instance earlier)"
expect "down says the unowned instance stays" says "$out" "left in place"
expect "another agent's down leaves the unowned app and data" live earlier
expect "another agent's down releases its VM claim" absent "$guest/.claim-attn-b"
as attn-earlier adopt --instance earlier >/dev/null
expect "the owner's adopt keeps the app and data" live earlier
expect "the owner can drive after adopting" says "$(as attn-earlier drive --instance earlier ping)" frontendReady
out="$(as attn-b up --instance earlier)"
expect "an adopted name is refused to others" says "$out" "belongs to attn-earlier"
expect "that refusal leaves the adopted app and data" live earlier
out="$(as attn-b adopt --instance earlier)"
expect "adopt refuses an owned instance" says "$out" "belongs to attn-earlier"
as attn-b down --instance earlier >/dev/null
as attn-earlier down --instance earlier >/dev/null
expect "the owner's down cleans the adopted instance" gone earlier
touch "$guest/.claim-attn-b"
out="$(as attn-b adopt --instance nothing)"
expect "adopt names a missing instance" says "$out" "no instance 'nothing'"
expect "adopt on a missing instance takes nothing" absent "$guest/vm-instance-owners/nothing"
as attn-b down --instance nothing >/dev/null

# A change under native/ rebuilds and reinstalls the app; an unchanged tree builds it once.
builds_of() { grep -c "^$1$" "$FAKE_BUILDS"; }
guest_source() { jq -r .sourceFingerprint "$guest/Applications/attn-$1.app/Contents/Resources/build-identity.json"; }
as attn-a up --instance rebuild >/dev/null
as attn-a up --instance rebuild >/dev/null
expect "an unchanged tree builds the app once" same "$(builds_of rebuild)" 1
before="$(guest_source rebuild)"
printf 'fn main() { println!("changed"); }\n' >"$checkout/native/src/main.rs"
as attn-a up --instance rebuild >/dev/null
expect "a change under native/ rebuilds the app" same "$(builds_of rebuild)" 2
expect "a change under native/ reinstalls the app" differ "$(guest_source rebuild)" "$before"
as attn-a down --instance rebuild >/dev/null

# The guest daemon serves the port the build claimed and baked into the app, not the
# instance's derived port, which another instance on the host may hold.
FAKE_BUILD_PORT=28748 as attn-a up --instance claimed >/dev/null
expect "the guest instance keeps the port its app was built with" same "$(cat "$guest/.attn-claimed/ws-port")" 28748
as attn-a down --instance claimed >/dev/null

# An app built before the build recorded its port is rebuilt, so the guest learns the port.
mkdir -p "$checkout/native/target/staged/attn-older.app/Contents/Resources"
printf '{"sourceFingerprint":"%s"}\n' "$(cd "$checkout" && bash scripts/source-fingerprint.sh --app native)" >"$checkout/native/target/staged/attn-older.app/Contents/Resources/build-identity.json"
as attn-a up --instance older >/dev/null
expect "an app with no recorded port is rebuilt" same "$(builds_of older)" 1
expect "the rebuilt app's port reaches the guest" same "$(cat "$guest/.attn-older/ws-port")" 9001
as attn-a down --instance older >/dev/null

expect "macvm starts every VM headless, without this Mac's clipboard or audio" same \
  "$(grep -o 'tart run[^"]*' "$script_dir/macvm")" 'tart run --no-graphics --no-clipboard --no-audio '

# Tests for scripts/macvm using an isolated HOME and fake tart/attn/launchctl/lockf.
macvm_home="$sandbox/macvm-home"
macvm_shims="$macvm_home/.local/share/mise/shims"
macvm_src="$sandbox/macvm-src"
mkdir -p "$macvm_shims" "$macvm_home/.tart/vms/macvm-base" "$macvm_src"
cp "$script_dir/macvm" "$macvm_src/macvm"
cp -R "$script_dir/macvm.d" "$macvm_src/macvm.d"
chmod +x "$macvm_src/macvm"
base_hash="$(cat "$macvm_src/macvm.d/guest.sh" "$macvm_src/macvm.d/display.swift" "$macvm_src/macvm.d/record.swift" | shasum -a 256 | cut -c1-16)"
base_image="$(sed -n 's/^IMAGE=//p' "$macvm_src/macvm")"
base_fb="$(sed -n 's/^FRAMEBUFFER=//p' "$macvm_src/macvm")"
base_target="$(sed -n 's/^GUEST_TARGET=//p' "$macvm_src/macvm")"
printf '%s %s %s %s\n' "$base_image" "$base_fb" "$base_target" "$base_hash" >"$macvm_home/.tart/vms/macvm-base/macvm-base-recipe"

cat >"$macvm_shims/launchctl" <<'FAKE'
#!/usr/bin/env bash
exit 0
FAKE

cat >"$macvm_shims/lockf" <<'FAKE'
#!/usr/bin/env bash
while getopts knst:w opt; do :; done
shift $((OPTIND))
"$@"
FAKE

cat >"$macvm_shims/tart" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
vms="$HOME/.tart/vms"
case "${1:-}" in
--version)
  printf '%s\n' "${FAKE_TART_VERSION:-2.43.0}"
  ;;
list)
  printf '['
  first=1
  for dir in "$vms"/*; do
    [ -d "$dir" ] || continue
    name="$(basename "$dir")"
    running=false
    if [ -f "$dir/.running" ]; then running=true; fi
    [ "$first" = 1 ] || printf ','
    first=0
    printf '{"Source":"local","Name":"%s","Running":%s}' "$name" "$running"
  done
  printf ']\n'
  ;;
clone)
  mkdir -p "$vms/$3"
  ;;
run)
  vm="${@: -1}"
  echo "$$" >"$vms/$vm/.pid"
  touch "$vms/$vm/.running"
  while [ -f "$vms/$vm/.running" ]; do sleep 0.1; done
  ;;
stop)
  rm -f "$vms/$2/.running"
  if [ -f "$vms/$2/.pid" ]; then
    kill "$(cat "$vms/$2/.pid")" 2>/dev/null || true
    rm -f "$vms/$2/.pid"
  fi
  ;;
delete)
  if [ -f "$vms/$2/.pid" ]; then
    kill "$(cat "$vms/$2/.pid")" 2>/dev/null || true
  fi
  rm -rf "$vms/$2"
  ;;
exec)
  if [ "$3" = /usr/bin/true ]; then exit 0; fi
  if [ "$3" = /bin/ps ]; then exit 0; fi
  if [ "$3" = /usr/bin/env ]; then exit 0; fi
  exit 0
  ;;
*) exit 0 ;;
esac
FAKE

cat >"$macvm_shims/attn" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
presence)
  printf '%s\n' "${FAKE_ATTN_SESSION:-sess-custom}"
  ;;
list)
  printf '%s|%s|%s\n' "${ATTN_INSTANCE:-}" "${ATTN_SOCKET_PATH:-}" "${ATTN_DATA_DIR:-}" >>"$HOME/attn-list.log"
  if [ "${ATTN_SOCKET_PATH:-}" = "/tmp/custom.sock" ] && [ "${ATTN_DATA_DIR:-}" = "/tmp/custom-data" ]; then
    printf '{"sessions":[{"id":"sess-custom","state":"working"}]}\n'
  else
    printf '{"sessions":[]}\n'
  fi
  ;;
esac
FAKE
chmod +x "$macvm_shims/"*

out="$(HOME="$macvm_home" FAKE_TART_VERSION=2.41.1 "$macvm_src/macvm" ls 2>&1 || true)"
expect "macvm refuses a Tart older than the one its display needs" says "$out" "tart 2.41.1 is older than 2.43.0"

vm_name=macvm-1
expect "macvm up boots a clone" same "$(HOME="$macvm_home" env -u ATTN_INSTANCE ATTN_INSIDE_APP=1 ATTN_WRAPPER_PATH="$macvm_shims/attn" ATTN_SOCKET_PATH=/tmp/custom.sock ATTN_DATA_DIR=/tmp/custom-data "$macvm_src/macvm" up)" "$vm_name"
claim_path="$macvm_home/.tart/vms/$vm_name/macvm-claims/attn-sess-custom"
expect "macvm claim records ATTN_SOCKET_PATH" same "$(sed -n 's/^attn_socket_path=//p' "$claim_path")" "/tmp/custom.sock"
expect "macvm claim records ATTN_DATA_DIR" same "$(sed -n 's/^attn_data_dir=//p' "$claim_path")" "/tmp/custom-data"

HOME="$macvm_home" WARM_LIMIT=0s QUIET_LIMIT=0s "$macvm_src/macvm" reap
expect "macvm reap passes ATTN_SOCKET_PATH and ATTN_DATA_DIR when ATTN_INSTANCE is empty" says "$(cat "$macvm_home/attn-list.log")" "|/tmp/custom.sock|/tmp/custom-data"
expect "macvm reap keeps a VM held by a working custom-socket attn session" [ -d "$macvm_home/.tart/vms/$vm_name" ]

# Missing or empty claim files do not abort macvm ls or macvm reap.
: >"$macvm_home/.tart/vms/$vm_name/macvm-claims/empty-claim"
ls_out="$(HOME="$macvm_home" "$macvm_src/macvm" ls 2>&1)"
expect "macvm ls tolerates empty claim files" same "$?" 0
expect "macvm ls still reports the working attn holder" says "$ls_out" "attn:sess-custom"
rm -f "$macvm_home/.tart/vms/$vm_name/macvm-claims/empty-claim"

# macvm down runs under lock and removes the claim file.
HOME="$macvm_home" env -u ATTN_INSTANCE ATTN_INSIDE_APP=1 ATTN_WRAPPER_PATH="$macvm_shims/attn" "$macvm_src/macvm" down >/dev/null 2>&1
expect "macvm down removes the holder claim" absent "$claim_path"

# macvm stop identifies the real caller before locking (not lockf).
stop_caller="$macvm_home/stop-caller-pid"
HOME="$macvm_home" env -u ATTN_INSIDE_APP perl -e 'open my $f, ">", shift or die; print $f "$$\n"; close $f; exit(system(@ARGV) >> 8)' "$stop_caller" "$macvm_src/macvm" stop "$vm_name" >/dev/null 2>&1
stop_line="$(tail -1 "$macvm_home/.local/state/macvm/stops.log")"
expect "macvm stop deletes the VM" absent "$macvm_home/.tart/vms/$vm_name"
expect "macvm stop logs a pid caller" says "$stop_line" "macvm stop by pid:"
stop_pid="$(sed -n 's/.*macvm stop by pid:\([0-9]*\).*/\1/p' <<<"$stop_line")"
expect "macvm stop logs its caller, not lockf" same "$stop_pid" "$(cat "$stop_caller")"

echo "vm_test: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
