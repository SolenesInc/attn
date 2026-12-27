#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
if ! command -v lsof >/dev/null; then
  echo 'PTY upgrade test requires lsof to discover historical daemon listeners (install lsof).' >&2
  exit 1
fi
if ! command -v fish >/dev/null; then
  echo 'PTY upgrade test requires fish to start agents through a fish login shell (install fish).' >&2
  exit 1
fi
test_root="$(mktemp -d "${TMPDIR:-/tmp}/attn-pty-upgrade.XXXXXX")"
trap 'rm -rf "$test_root"' EXIT

if [ -z "${ATTN_TEST_PTY_HOST:-}" ]; then
  ATTN_TEST_PTY_HOST="$(bash scripts/lib/rust-build-store.sh provide attn-pty-host)"
  export ATTN_TEST_PTY_HOST
fi
if [ -z "${ATTN_TEST_PTY_HOST_VARIANTS:-}" ]; then
  ATTN_TEST_PTY_HOST_VARIANTS="$(bash scripts/lib/rust-build-store.sh provide-variants pty-host/test-variants)"
  export ATTN_TEST_PTY_HOST_VARIANTS
fi
# gh asks with the login of the caller or GH_TOKEN. GitHub refused a CI job that asked without one with 403 (run 52045293218).
download_release() {
  local tag="$1" dir="$2" arch program
  local download=(gh release download ${tag:+"$tag"} --repo SolenesInc/attn)
  mkdir -p "$dir"
  case "$(go env GOOS)" in
    linux)
      arch="$(go env GOARCH)"
      "${download[@]}" --dir "$dir" --pattern "attn-linux-$arch" --pattern "attn-pty-host-linux-$arch" --pattern "attnd-linux-$arch"
      for program in attn attn-pty-host attnd; do
        if [ "$program" = attnd ] && [ ! -e "$dir/attnd-linux-$arch" ]; then continue; fi
        mv "$dir/$program-linux-$arch" "$dir/$program"
        chmod +x "$dir/$program"
      done
      ;;
    darwin)
      "${download[@]}" --pattern attn_aarch64.app.tar.gz --output - |
        tar -xz --strip-components=3 -C "$dir" attn.app/Contents/MacOS
      ;;
    *)
      echo "No released attn for $(go env GOOS)." >&2
      exit 1
      ;;
  esac
}
if [ -z "${ATTN_UPGRADE_RELEASE_BIN:-}" ]; then
  download_release "" "$test_root/release"
  export ATTN_UPGRADE_RELEASE_BIN="$test_root/release/attn"
  export ATTN_UPGRADE_RELEASE_HOST="$test_root/release/attn-pty-host"
fi
if [ -z "${ATTN_UPGRADE_ADDRESS_RELEASE_BIN:-}" ]; then
  last_release_accepting_outpost_addresses=v0.13.0
  download_release "$last_release_accepting_outpost_addresses" "$test_root/address-release"
  export ATTN_UPGRADE_ADDRESS_RELEASE_BIN="$test_root/address-release/attn"
  export ATTN_UPGRADE_ADDRESS_RELEASE_HOST="$test_root/address-release/attn-pty-host"
fi
if [ -z "${ATTN_UPGRADE_WORKER_RELEASE_BIN:-}" ]; then
  last_release_with_dedicated_workers=v0.15.0
  download_release "$last_release_with_dedicated_workers" "$test_root/worker-release"
  export ATTN_UPGRADE_WORKER_RELEASE_BIN="$test_root/worker-release/attn"
  export ATTN_UPGRADE_WORKER_RELEASE_HOST="$test_root/worker-release/attn-pty-host"
fi
echo "Previous release under test: $("$ATTN_UPGRADE_RELEASE_BIN" --version)"
if [ -z "${ATTN_E2E_BIN:-}" ]; then
  make build DAEMON_OUTPUT="$test_root/current/attnd" OUTPUT="$test_root/current/attn"
  export ATTN_E2E_BIN="$test_root/current/attn"
fi
if [ "${CI:-}" = true ] && [ "$(go env GOOS)" = linux ]; then
  go test ./cmd/attnd -run '^(TestAnUpdateFromTheRelease.*|TestAfterAnUpdateAReboot.*|TestAnOutpostOnTheRelease.*|TestAnOutpostAddedByAddress.*)$' -count=1 -timeout=180s -v "$@"
  go test ./cmd/attnd -run '^TestDirectLaunchStartsAgentsThroughTheUsersLoginShell$/^the_login_shell_is_fish$' -count=1 -timeout=180s -v "$@"
else
  go test ./cmd/attnd -run '^(TestSessionsSurviveDaemonRestartsAndSharedHostGenerations|TestAnUpdateFromTheRelease.*|TestAFreshInstallFindsItsHost.*|TestAfterAnUpdateAReboot.*|TestDirectLaunchStartsAgents.*|TestTerminalTextSurvivesAnUpgrade|TestAPhoneThatReconnectsWhileTheHomeStartsOpensItsTerminalOnceTheHomeHasRecovered|TestKillingTheDaemonDuringAHostMove.*|TestAnOutpostOnTheRelease.*|TestAnOutpostAddedByAddress.*)$' -count=1 -timeout=180s -v "$@"
fi
