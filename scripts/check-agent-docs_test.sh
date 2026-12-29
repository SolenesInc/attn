#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-check-agent-docs-test.XXXXXX")" && pwd)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/.agents/skills/demo" "$work/.claude/skills" "$work/docs/internal"
printf '# Root\nSee [glossary](docs/internal/glossary.md).\n' >"$work/AGENTS.md"
ln -s AGENTS.md "$work/CLAUDE.md"
printf '# Demo\n' >"$work/.agents/skills/demo/SKILL.md"
ln -s ../../.agents/skills/demo "$work/.claude/skills/demo"
printf '# Glossary\n\n```text\nitem  a thing\n```\n\n## Notes\n' >"$work/docs/internal/glossary.md"

run() {
  CHECK_AGENT_DOCS_ROOT="$work" bash "$root/scripts/check-agent-docs" >"$work/out" 2>&1
}

fail() {
  echo "check-agent-docs_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

run || fail "clean fixture failed"

ln -s ../../.agents/skills/ghost "$work/.claude/skills/ghost"
if run; then fail "dangling skill symlink was accepted"; fi
grep -qF 'dangling symlink' "$work/out" || fail "missing dangling skill message"
rm "$work/.claude/skills/ghost"

mkdir -p "$work/sub"
printf '# Sub\n' >"$work/sub/AGENTS.md"
if run; then fail "AGENTS.md without CLAUDE.md symlink was accepted"; fi
grep -qF 'sub/AGENTS.md is missing sibling symlink' "$work/out" || fail "missing CLAUDE.md symlink message"
ln -s AGENTS.md "$work/sub/CLAUDE.md"

printf '# Sub\nSee [missing](nope.md).\n' >"$work/sub/AGENTS.md"
if run; then fail "broken relative markdown link was accepted"; fi
grep -qF "broken relative link 'nope.md'" "$work/out" || fail "missing broken link message"
printf '# Sub\n' >"$work/sub/AGENTS.md"

printf '\n| a | b |\n|---|---|\n| 1 | 2 |\n' >>"$work/docs/internal/glossary.md"
if run; then fail "markdown table in glossary was accepted"; fi
grep -qF 'markdown table' "$work/out" || fail "missing glossary table message"
printf '# Glossary\n\n```text\nitem  a thing\n```\n\n## Notes\n' >"$work/docs/internal/glossary.md"

printf '# Root\n\n- Never start a full list. The user\n  ordered this on 27 December 2026.\n' >"$work/AGENTS.md"
if run; then fail "decision history in AGENTS.md was accepted"; fi
grep -qF "AGENTS.md:3: 'The user ordered this' is history" "$work/out" || fail "missing decision history message"
grep -qF "AGENTS.md:4: '27 December' is history" "$work/out" || fail "missing date message"
printf '# Root\nThe protocol is `2026-07-28`, see [it](https://example.com/2026-07-28/spec). Of 8 may be 3. The user may decide this.\n' >"$work/AGENTS.md"
run || fail "a quoted protocol date failed"

mkdir -p "$work/scripts/bench"
printf '# Bench\nA probe on 2026-12-08 took 14 ms.\n' >"$work/scripts/bench/README.md"
if run; then fail "dated probe in a script README was accepted"; fi
grep -qF "scripts/bench/README.md:2: '2026-12-08' is history" "$work/out" || fail "missing script README date message"
rm -r "$work/scripts"

mkdir -p "$work/docs/internal/harnesses"
printf '# Harnesses\n' >"$work/docs/internal/harnesses.md"
printf '# Foo\n' >"$work/docs/internal/harnesses/foo.md"
if run; then fail "unlinked harness note was accepted"; fi
grep -qF 'docs/internal/harnesses/foo.md is not linked from docs/internal/harnesses.md' "$work/out" || fail "missing unlinked harness note message"
printf '# Harnesses\n- [foo](harnesses/foo.md)\n' >"$work/docs/internal/harnesses.md"
run || fail "linked harness note failed"

mkdir -p "$work/.agents/skills/drive-attn/features"
ln -s ../../.agents/skills/drive-attn "$work/.claude/skills/drive-attn"
printf '# Foo\n' >"$work/.agents/skills/drive-attn/features/foo.md"
printf '# Index\n- [foo](foo.md)\n- [foo again](foo.md)\n' >"$work/.agents/skills/drive-attn/features/README.md"
if run; then fail "duplicate feature index link was accepted"; fi
grep -qF 'links foo.md more than once' "$work/out" || fail "missing duplicate feature link message"

printf '# Index\n- [foo](foo.md)\n' >"$work/.agents/skills/drive-attn/features/README.md"
long_desc="$(python3 -c 'print("word " * 90)')"
printf '# Foo\n\n## Sub-features\n\n- `bloated`: %s\n' "$long_desc" >"$work/.agents/skills/drive-attn/features/foo.md"
if run; then fail "oversized ## Sub-features bullet was accepted"; fi
grep -qF '## Sub-features bullet is' "$work/out" || fail "missing oversized sub-feature message"

wrapped_desc="$(python3 -c 'print("\n  ".join(["word " * 15] * 6))')"
printf '# Foo\n\n## Sub-features\n\n- `wrapped`: %s\n' "$wrapped_desc" >"$work/.agents/skills/drive-attn/features/foo.md"
if run; then fail "wrapped oversized ## Sub-features bullet was accepted"; fi
grep -qF '## Sub-features bullet is' "$work/out" || fail "missing wrapped oversized sub-feature message"

printf '# Foo\n\n## Sub-features\n\n- `short`: one concise user-facing sentence.\n' >"$work/.agents/skills/drive-attn/features/foo.md"
run || fail "concise ## Sub-features bullet failed"

python3 -c 'print("# Foo\n\n" + "A fact.\n" * 2000)' >"$work/.agents/skills/drive-attn/features/foo.md"
run || fail "a long feature file without checks failed"
printf 'drive "It works"\n' >"$work/.agents/skills/drive-attn/features/foo.drive"
if run; then fail "oversized card was accepted"; fi
grep -qF 'features/foo.md is 16008 bytes (limit 14000 for a card)' "$work/out" || fail "missing oversized card message"
printf '# Foo\n\nA fact.\n' >"$work/.agents/skills/drive-attn/features/foo.md"
run || fail "a short card failed"
printf 'drive "It works"\n  ! grep -q x y || _fail "x is in y"\n' >"$work/.agents/skills/drive-attn/features/foo.drive"
run || fail "a negated line that can fail was refused"
printf 'drive "It works"\n  ! grep -q x y\n' >"$work/.agents/skills/drive-attn/features/foo.drive"
if run; then fail "a negated line that cannot fail was accepted"; fi
grep -qF 'features/foo.drive:2: a line that starts with ! can never fail a check' "$work/out" || fail "missing negated line message"
printf 'drive "It works"\n' >"$work/.agents/skills/drive-attn/features/foo.drive"
printf 'drive "It works"\n' >"$work/.agents/skills/drive-attn/features/bar.drive"
if run; then fail "checks without a card were accepted"; fi
grep -qF 'features/bar.drive has no card bar.md beside it' "$work/out" || fail "missing card message"

echo "check-agent-docs_test: ok"
