#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-generate-rust-protocol-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

schema="$work/schema"
mkdir -p "$schema"
version="$work/protocol_version.go"
out="$work/generated.rs"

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
cat >"$schema/NewEnum.json" <<'EOF'
{"type":"string","enum":["first_case","second-case"]}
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
    --output "$out" >"$work/err" 2>&1
}

run_gen || fail "valid fixture failed"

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

echo "generate-rust-protocol_test: ok"
