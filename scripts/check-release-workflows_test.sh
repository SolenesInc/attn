#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check="$root/scripts/check-release-workflows"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-release-workflows-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT

fail() { echo "check-release-workflows test: $1" >&2; exit 1; }

# 1. Real repository passes.
"$check" "$root" || fail "real repository failed check-release-workflows"

# 2. Synthetic fixture checks: one case per distinct rule of scripts/check-release-workflows,
# independent of formatting or step names in live workflow files.
write_valid_fixture() {
  local dir="$1"
  mkdir -p "$dir/.github/actions/setup-toolchains" "$dir/.github/actions/cached-helper" "$dir/.github/workflows"

  cat > "$dir/.github/actions/setup-toolchains/action.yml" <<'YAML'
name: Set up toolchains
inputs:
  cache:
    required: false
    default: 'true'
  go:
    required: false
    default: 'false'
  go-cache:
    required: false
    default: 'true'
runs:
  using: composite
  steps:
    - name: Restore Go toolchain
      if: inputs.go == 'true' && inputs.cache == 'true'
      uses: actions/cache/restore@v4
      with:
        path: /tmp/go
        key: go-key
    - name: Set up Go
      if: inputs.go == 'true'
      uses: actions/setup-go@v5
      with:
        go-version: '1.27.1'
        cache: ${{ inputs.cache == 'true' && inputs.go-cache == 'true' }}
    - name: Set up Zig
      uses: mlugg/setup-zig@v2
      with:
        version: '0.15.0'
        use-cache: false
YAML

  cat > "$dir/.github/actions/cached-helper/action.yml" <<'YAML'
name: Cached helper
runs:
  using: composite
  steps:
    - uses: actions/cache/restore@v4
      with:
        path: /tmp/helper
        key: helper
YAML

  cat > "$dir/.github/workflows/release-sample.yml" <<'YAML'
name: Release sample
env:
  KILN: local
on:
  workflow_dispatch:
jobs:
  build:
    runs-on: ubuntu-24.04
    steps:
      - uses: ./.github/actions/setup-toolchains
        with:
          cache: 'false'
          go: 'true'
      - uses: anomalyco/blood/.github/actions/setup-blood@v0.0.26
        with:
          cache: 'false'
      - uses: actions/setup-go@v5
        with:
          go-version-file: go.mod
          cache: false
      - run: echo ok
YAML

  # Non-release CI workflow with caches and without KILN: local must be ignored.
  cat > "$dir/.github/workflows/ci.yml" <<'YAML'
name: CI
on:
  push:
jobs:
  test:
    runs-on: ubuntu-24.04
    steps:
      - uses: ./.github/actions/setup-toolchains
        with:
          go: 'true'
      - uses: actions/cache/restore@v4
        with:
          path: /tmp/ci
          key: ci
YAML
}

base="$work/valid"
write_valid_fixture "$base"
"$check" "$base" || fail "valid synthetic fixture failed check-release-workflows"

expect_fail() {
  local name="$1" expect_pattern="$2" py_edit="$3"
  local copy="$work/case-$name"
  mkdir -p "$copy"
  cp -R "$base/.github" "$copy/.github"
  python3 - "$copy" <<PY
from pathlib import Path
import sys
repo = Path(sys.argv[1])
$py_edit
PY
  if "$check" "$copy" 2>"$work/case-$name.err"; then
    fail "case '$name' unexpectedly passed check-release-workflows"
  fi
  grep -qE "$expect_pattern" "$work/case-$name.err" || {
    echo "case '$name' failed with unexpected message:" >&2
    cat "$work/case-$name.err" >&2
    exit 1
  }
}

expect_fail "missing-kiln-local" "release-sample\.yml.*KILN: local" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text().replace("  KILN: local\n", ""))
'

expect_fail "kiln-override-in-job" "release-sample\.yml.*overrides KILN" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text().replace("    runs-on: ubuntu-24.04\n", "    runs-on: ubuntu-24.04\n    env:\n      KILN: remote\n"))
'

expect_fail "kiln-ci-proxy-set" "release-sample\.yml.*KILN_CI_PROXY" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text().replace("  KILN: local\n", "  KILN: local\n  KILN_CI_PROXY: https://proxy.invalid\n"))
'

expect_fail "setup-toolchains-missing-cache-false" "release-sample\.yml.*setup-toolchains.*cache" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text().replace("          cache: '\''false'\''\n          go: '\''true'\''", "          go: '\''true'\''"))
'

expect_fail "setup-blood-missing-cache-false" "release-sample\.yml.*setup-blood.*cache" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text().replace("      - uses: anomalyco/blood/.github/actions/setup-blood@v0.0.26\n        with:\n          cache: '\''false'\''", "      - uses: anomalyco/blood/.github/actions/setup-blood@v0.0.26"))
'

expect_fail "setup-go-missing-cache-false" "release-sample\.yml.*actions/setup-go" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text().replace("          cache: false\n", ""))
'

expect_fail "actions-cache-restore-forbidden" "release-sample\.yml.*actions/cache/restore" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text() + "      - uses: actions/cache/restore@v4\n        with:\n          path: /tmp/x\n          key: x\n")
'

expect_fail "rust-cache-forbidden" "release-sample\.yml.*rust-cache" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text() + "      - uses: Swatinem/rust-cache@v2\n")
'

expect_fail "local-cached-action-forbidden" "release-sample\.yml.*cached-helper.*Actions cache" '
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text() + "      - uses: ./.github/actions/cached-helper\n")
'

expect_fail "setup-toolchains-action-ungated-restore" "setup-toolchains/action\.yml.*inputs\.cache == 'true'" '
p = repo / ".github/actions/setup-toolchains/action.yml"
p.write_text(p.read_text().replace("if: inputs.go == '\''true'\'' && inputs.cache == '\''true'\''", "if: inputs.go == '\''true'\''"))
'

expect_fail "setup-toolchains-action-ungated-setup-go" "setup-toolchains/action\.yml.*actions/setup-go" '
p = repo / ".github/actions/setup-toolchains/action.yml"
p.write_text(p.read_text().replace("cache: ${{ inputs.cache == '\''true'\'' && inputs.go-cache == '\''true'\'' }}", "cache: ${{ inputs.go-cache }}"))
'

expect_fail "signing-heuristic-discovers-unlisted-workflow" "custom-ship\.yml.*KILN: local" '
(repo / ".github/workflows/custom-ship.yml").write_text(
    "name: Ship\non:\n  workflow_dispatch:\njobs:\n  ship:\n    runs-on: macos-15\n    steps:\n      - uses: ./.github/actions/apple-signing\n"
)
'

expect_fail "packages-write-heuristic-discovers-unlisted-workflow" "container\.yml.*KILN: local" '
(repo / ".github/workflows/container.yml").write_text(
    "name: Image\non:\n  workflow_dispatch:\njobs:\n  push:\n    permissions:\n      packages: write\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo push\n"
)
'

expect_fail "called-workflow-id-token-write-forbidden" "ci-called\.yml.*id-token: write" '
(repo / ".github/workflows/ci-called.yml").write_text(
    "name: Called\non:\n  workflow_call:\njobs:\n  programs:\n    permissions:\n      contents: read\n      id-token: write\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo ok\n"
)
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text() + "  called:\n    uses: ./.github/workflows/ci-called.yml\n")
'

expect_fail "called-workflow-kiln-ci-proxy-input-forbidden" "ci-called\.yml.*kiln-ci-proxy" '
(repo / ".github/workflows/ci-called.yml").write_text(
    "name: Called\non:\n  workflow_call:\njobs:\n  programs:\n    permissions:\n      contents: read\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: ./.github/actions/share-built-attnd\n        with:\n          kiln-ci-proxy: https://proxy.invalid\n"
)
p = repo / ".github/workflows/release-sample.yml"
p.write_text(p.read_text() + "  called:\n    uses: ./.github/workflows/ci-called.yml\n")
'

echo "check-release-workflows: all cases passed"
