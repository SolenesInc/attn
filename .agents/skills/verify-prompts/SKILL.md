---
name: verify-prompts
description: Use before landing or opening a pull request whose changes edit product prompts (`internal/prompts/**`), tool/CLI/MCP catalog text (`internal/catalog/content/*.yaml`), embedded agent guides (`internal/modules/*.md`, `internal/modules/attn.d.luau`, `internal/surface/{guide.md,reference.md,catalog/**}`, `internal/viewlang/{reference.md,catalog/**}`), or bundled skills.
---

# Verify prompts

Agents often append product narration, obvious advice, duplicate rules, or
unevaluated steering prose to prompts, tool descriptions, and guides. Check
every changed agent-facing prompt holistically against everything the same
recipient receives. Report findings. Do not edit.

`cmd/prompt-editor/authoring.md` is the source of truth for prompt authoring and
the four-question Cut Test. Read it first. This skill does not repeat it.

## Read

1. List every changed prompt surface and current budgets:
   `go run ./cmd/prompt-editor surfaces --base origin/main`.
2. When `internal/prompts/**` changed, render what each recipient receives:
   `go run ./cmd/prompt-editor compare --base origin/main --json`, then
   `go run ./cmd/prompt-editor context <event> --base origin/main` for each
   affected event.
3. Read each changed file whole as it is now and as it was on the base.
4. Read the sibling surfaces the same recipient loads together:
   - For launch or MCP server instructions (`session/launch`, `server.yaml`,
     `map:` rows, `upfront: true` commands): inspect both `session/launch`
     (tools and CLI, terminal and chat) and the full rendered MCP
     `instructions`, `attn_record`, and `attn_do` descriptions.
   - For a command family (`internal/catalog/content/<family>.yaml`): read the
     group doc, all commands in the family, its generated reference, and any
     embedded guide (`internal/modules/`, `internal/surface/`,
     `internal/viewlang/`).
   - For a bundled skill (`internal/prompts/content/skills/**`): read the skill,
     its parent/sibling skills, and `session/launch` to catch duplicated rules.

## Judge each change

Judge every changed passage against `cmd/prompt-editor/authoring.md` (including
its four-question Cut Test),
`internal/prompts/content/skills/attn-workflow/references/technical-writing.md`,
and `docs/internal/glossary.md`:

- Does each added or changed passage pass all four Cut Test questions in
  `cmd/prompt-editor/authoring.md`?
- For any behavior-steering addition, does the review direction carry a
  before/after eval receipt or an explicit user waiver? Block additions that
  lack both.
- If the change adds a capability to an intent map or launch prompt, does
  `scripts/agent-bench/instance/probes.ts` cover it with a probe?
- Does the rendered text hold for every recipient that receives it (terminal
  and chat, MCP tools and CLI, Mac, Linux, and phone) without legacy glossary
  names?

## Report

Report only concrete defects that waste context, mislead an agent, duplicate a
loaded rule, or add un-evaled steering. Skip wording preferences when the
meaning is clear, and accept one eval receipt covering a steering change and
its pointers.

For each finding, give:

- the file and passage
- which test above it fails (quoting both places for duplication or conflict, or
  noting the missing eval receipt for steering)
- the concrete fix: delete, move to refusal/output/on-demand, or the full
  direct rewrite

If no change has a finding, say so in one line.
