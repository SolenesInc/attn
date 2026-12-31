#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-generate-rust-protocol-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

schema="$work/schema"
mkdir -p "$schema"
version="$work/protocol_version.go"
out="$work/generated.rs"
legacy_enums="$work/rust-protocol-legacy-enums.txt"
legacy_scalars="$work/rust-protocol-legacy-scalars.txt"

cat >"$version" <<'EOF'
package protocol

const ProtocolVersion = "0123456789abcdef"
const ModuleAPIOldest = 1
const ModuleAPINewest = 2
EOF

cat >"$schema/Response.json" <<'EOF'
{"type":"object","properties":{}}
EOF
cat >"$schema/AgentCloseRule.json" <<'EOF'
{"type":"string","enum":["self","dispatcher","chief_of_staff"]}
EOF
cat >"$schema/LegacyEnum.json" <<'EOF'
{"type":"string","enum":["alpha","beta"]}
EOF
cat >"$schema/NewEnum.json" <<'EOF'
{"type":"string","enum":["first_case","second-case"]}
EOF
cat >"$schema/LegacyScalar.json" <<'EOF'
{"type":"string"}
EOF
cat >"$schema/NewScalar.json" <<'EOF'
{"type":"string"}
EOF
cat >"$schema/SavedPath.json" <<'EOF'
{"type":"string"}
EOF
cat >"$schema/DisplayReason.json" <<'EOF'
{"type":"string"}
EOF

fail() {
  echo "generate-rust-protocol_test: $1" >&2
  cat "$work/err" >&2 || true
  exit 1
}

run_gen() {
  node "$root/scripts/generate-rust-protocol.mjs" \
    --schema-dir "$schema" \
    --version-file "$version" \
    --legacy-enums "$legacy_enums" \
    --legacy-scalars "$legacy_scalars" \
    --output "$out" >"$work/err" 2>&1
}

printf 'LegacyEnum\n' >"$legacy_enums"
printf 'LegacyScalar\n' >"$legacy_scalars"
run_gen || fail "valid fixture failed"

grep -qF 'pub type LegacyEnum = String;' "$out" || fail "legacy enum was not aliased"
grep -qF 'pub type LegacyScalar = String;' "$out" || fail "legacy scalar was not aliased"
grep -qF 'wire_scalar!(NewScalar);' "$out" || fail "new scalar did not auto-generate wire_scalar!"
grep -qF 'pub use crate::SavedPath;' "$out" || fail "SavedPath custom re-export missing"
grep -qF 'pub use crate::DisplayReason;' "$out" || fail "DisplayReason custom re-export missing"

grep -qF 'wire_enum!(NewEnum {' "$out" || fail "new enum did not auto-generate wire_enum!"
grep -qF 'FirstCase => "first_case",' "$out" || fail "snake_case variant missing"
grep -qF 'SecondCase => "second-case",' "$out" || fail "hyphenated variant missing"

grep -qF 'wire_enum!(AgentCloseRule {' "$out" || fail "AgentCloseRule did not auto-generate wire_enum!"
grep -qF 'Itself => "self",' "$out" || fail "AgentCloseRule self did not map to Itself"
grep -qF 'Dispatcher => "dispatcher",' "$out" || fail "AgentCloseRule dispatcher missing"
grep -qF 'ChiefOfStaff => "chief_of_staff",' "$out" || fail "AgentCloseRule chief_of_staff missing"

# Stale enum entry must fail.
printf 'GhostEnum\nLegacyEnum\n' >"$legacy_enums"
if run_gen; then fail "accepted stale enum allowlist entry"; fi
grep -qF 'stale enum allowlist entry "GhostEnum"' "$work/err" || fail "missing stale enum diagnostic"

# Custom type listed in scalar allowlist must fail as stale.
printf 'LegacyEnum\n' >"$legacy_enums"
printf 'LegacyScalar\nSavedPath\n' >"$legacy_scalars"
if run_gen; then fail "accepted custom type SavedPath in scalar allowlist"; fi
grep -qF 'stale scalar allowlist entry "SavedPath"' "$work/err" || fail "missing stale scalar diagnostic"

# Unsorted enum allowlist must fail.
cat >"$schema/AlphaEnum.json" <<'EOF'
{"type":"string","enum":["one"]}
EOF
printf 'LegacyEnum\nAlphaEnum\n' >"$legacy_enums"
printf 'LegacyScalar\n' >"$legacy_scalars"
if run_gen; then fail "accepted unsorted enum allowlist"; fi
grep -qF 'unsorted enum allowlist entry' "$work/err" || fail "missing unsorted enum diagnostic"

# Duplicate enum allowlist entry must fail.
printf 'AlphaEnum\nAlphaEnum\n' >"$legacy_enums"
if run_gen; then fail "accepted duplicate enum allowlist entry"; fi
grep -qF 'duplicate enum allowlist entry' "$work/err" || fail "missing duplicate enum diagnostic"

# Unsorted scalar allowlist must fail.
cat >"$schema/AlphaScalar.json" <<'EOF'
{"type":"string"}
EOF
printf 'AlphaEnum\nLegacyEnum\n' >"$legacy_enums"
printf 'LegacyScalar\nAlphaScalar\n' >"$legacy_scalars"
if run_gen; then fail "accepted unsorted scalar allowlist"; fi
grep -qF 'unsorted scalar allowlist entry' "$work/err" || fail "missing unsorted scalar diagnostic"

# Empty allowlists must succeed and type every enum and scalar.
: >"$legacy_enums"
: >"$legacy_scalars"
run_gen || fail "empty allowlists failed"
grep -qF 'wire_enum!(LegacyEnum {' "$out" || fail "empty enum allowlist did not type LegacyEnum"
grep -qF 'wire_scalar!(LegacyScalar);' "$out" || fail "empty scalar allowlist did not type LegacyScalar"

echo "generate-rust-protocol_test: ok"
