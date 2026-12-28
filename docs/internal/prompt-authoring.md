# Edit product prompts

Follow `cmd/prompt-editor/authoring.md` (including its four-question Cut Test)
for every edit to an agent-facing prompt surface: `internal/prompts/**`,
`internal/catalog/content/*.yaml`, `internal/modules/*.md`,
`internal/modules/attn.d.luau`, and `internal/surface/{guide.md,reference.md}`, whose kinds come from `blood/surfacegen/catalog.blood`.

Run `go run ./cmd/prompt-editor help` for subcommands (`surfaces`, `context`,
`list`, `inspect`, `uses`, `situations`, `compare`, `show`), and inspect
`internal/prompts/model.go` for the Go composition DSL.

- Use `go run ./cmd/prompt-editor surfaces --base origin/main` to see sizes,
  budgets, and changed files across all prompt surfaces in one view.
- Keep branching in Go (`internal/prompts/`) and `{{name}}` substitutions in
  Markdown (`internal/prompts/content/`). Add scenarios in
  `internal/prompts/scenarios/` and multi-event sequences in
  `internal/prompts/situations/`.
- When presenting prompt changes to the user, start `make prompt-editor` in a
  persistent terminal if none is running, open the changed event or situation
  with `go run ./cmd/prompt-editor show --situation <id> --open`, and share the
  URL while keeping the server running.
- Verify with `make check-prompts`, `make check-types`, `make test-prompt-editor`,
  and the `verify-prompts` skill before landing.
- **Capability discovery probes** (spends tokens; not in CI):
  `bun scripts/agent-bench/instance/bench.ts --instance <name> --tasks probes --harness claude,codex,opencode@opencode/deepseek-v4.1-flash-free`
  (`scripts/agent-bench/README.md`). Every new mapped capability family requires
  a probe in `scripts/agent-bench/instance/probes.ts` (enforced by
  `TestEveryMappedFamilyHasABenchProbe`).
- **Behavior-steering evals** (spends tokens; not in CI): run
  `scripts/agent-bench` (product prompts) or `scripts/workflow-eval` (workflow
  skills) before landing a behavior-steering change and cite the before/after
  receipt.
- **Workflow scorecard** (no model calls): driven by
  `.agents/skills/improve-workflow/SKILL.md` (`node scripts/workflow-scorecard.mjs --help`).

## What needs the user

- Estimate an eval's cost at API prices before you run it. Up to $10, run it
  without asking. Above that, ask the user first. A skill that sets its own
  limit keeps it.
- Ask the user to approve the exact text of a new or changed prompt surface
  before you land it, also when only agents read it, such as a refusal or a
  hint.

## Corrected classes

Classes fixed with `attn-workflow`'s Correction process. If a class recurs, the
guard below did not hold; move it to a higher level in the same change.

| Class | Instance | What prevents it |
|---|---|---|
| Unactionable narration, obvious prose, cross-surface duplication, or un-evaled behavior steering in product prompts, tool docs, or guides | `shape-crew-v3-member-you-message` (`"A card does not take the keyboard when it is drawn"`); `internal/modules/guide.md` (35 KB); `internal/prompts/content/everyone/session/file-paths.md` (`5a9246264c`); `doc_patch`/`seed_patch` `upfront: true` (`9284568e85`) | Unified `prompt-editor surfaces` inventory + split module guides + single-home API types (`attn.d.luau`) + no `plain form:` in `cmd/surfacegen` (L1); `needs_doc: true` on DSL arg types blocking `upfront: true` in `catalog.go` (L2); `MaxGroupDocChars`, `TestEveryMappedFamilyHasABenchProbe`, `internal/prompts/budget_test.go`, `internal/modules/guide_test.go`, and widened `check-prompts`/`check-types` in `scripts/land-gate.sh` (L3); before/after eval receipts for steering (L4); four-question Cut Test in `cmd/prompt-editor/authoring.md` enforced by `.agents/skills/verify-prompts/SKILL.md` and `review-main/finding.md` (L5) |
| A text for one kind of agent reaches another, or a rule changed for one contradicts what the other reads | `e2cc5b18d8` told every agent in `agent-trust.md` to do what other agents reasonably ask, and bots got it beside their own `bot-tools.md`, which says never to act on such a message | `blood/promptreaders` in `make check-prompts` and `scripts/land-gate.sh` refuses a text from a folder that is not for its reader (L3); `prompt-editor surfaces` names the readers of a changed text and what bots get in its place; the folder rules in `cmd/prompt-editor/authoring.md`, enforced by `.agents/skills/verify-prompts/SKILL.md` (L5) |
