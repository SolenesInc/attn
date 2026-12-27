---
name: verify-docs
description: Use before landing or opening a pull request whose changes edit repository docs (`docs/**`, `README.md`, `scripts/**/README.md`), maintainer agent guidance (`**/AGENTS.md`, `.agents/skills/**`, `cmd/prompt-editor/authoring.md`), or the glossary. (Use `verify-prompts` for product prompts, catalog YAML, embedded agent guides, and bundled skills.)
---

# Verify docs

Agents often read a small part of a file and add to the part, ignoring the
text around it. The result repeats, contradicts or buries what was already
there. Check that each changed text still reads as one coherent whole. Report
findings. Do not edit.

This skill covers:

- Repository Markdown anywhere outside product-prompt surfaces (`docs/**`,
  `**/AGENTS.md`, `.agents/skills/**`, `cmd/prompt-editor/authoring.md`,
  `README.md` files), except changelogs

Product prompts (`internal/prompts/**`), tool/CLI/MCP catalog text
(`internal/catalog/content/*.yaml`), embedded agent guides
(`internal/modules/`, `internal/surface/`), and bundled skills are verified by
`verify-prompts`.

## Read

1. List the changed text: `git diff --stat "$(git merge-base HEAD origin/main)"`
   and the new files in `git ls-files --others --exclude-standard`.
2. Read each changed file whole as it is now, and as it was on the base.
3. Find the other places that cover the same subject. Search `docs/`, every
   `AGENTS.md`, and `.agents/skills` for the terms the change uses, and read
   those passages.
4. For the glossary, also apply the rules of the glossary skill.

## Judge each change

- Does the change follow `AGENTS.md` ("Documentation" and "Working rules"),
  `internal/prompts/content/skills/attn-workflow/references/technical-writing.md`,
  and (for harness notes) `docs/internal/harnesses.md`? In particular, reject
  duplicating a rule across homes, implementation notes, prose restating code
  or allowlists, or a new `docs/internal/` file for traps local to one
  directory. Name the single home that should own a duplicated statement.
- Does the change contradict the rest of the text, another doc, the glossary
  or the code?
- Does the change belong where it was added? A new paragraph at the end, or a
  new rule beside an older rule on the same subject, usually means the older
  text needed a rewrite instead.
- Does the whole text still read in order? Terms are defined before they are
  used, sections follow from each other, and lists stay parallel.
- Does anything now refer to a renamed or removed thing, or give an example
  that is no longer true?
- Does the change use glossary terms, and no legacy names?
- Text that agents load in every session, like `AGENTS.md` and the glossary,
  costs context everywhere. Does each added line earn that cost?

## Report

For each finding, give:

- the file and the passage
- the problem, quoting both places for a duplication or contradiction
- the full rewritten passage, written as one coherent text, not a patch on
  the patch

If no change has a finding, say so in one line.

## Corrected classes

If a class below recurs, its guard did not hold. Move it to a higher level in
the same change.

| Class | Instance | What prevents it |
|---|---|---|
| Maintainer docs that record who decided a rule and when, or a probe's dates and raw runs, beside the rule | `AGENTS.md`: `The user ordered this on 27 December 2026: full lists had taken 226 hours of two machines in a week` (`24de4f8cbc`) | `scripts/check-agent-docs`, in `scripts/land-gate.sh` and CI, refuses a calendar date and `the user decided this` in the prose of every `AGENTS.md`, `.agents/skills/`, `docs/internal/` and the READMEs under `scripts/`. It allows dates in code and in the log `rune-syncs.md`. It does not see an anecdote with no date |
