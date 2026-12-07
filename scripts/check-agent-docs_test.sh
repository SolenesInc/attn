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

echo "check-agent-docs_test: ok"
