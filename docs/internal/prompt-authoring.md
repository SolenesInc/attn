# Edit product prompts

Follow `cmd/prompt-editor/authoring.md` for every prompt edit, run
`go run ./cmd/prompt-editor help` for subcommands (`context`, `list`, `inspect`,
`uses`, `situations`, `compare`, `show`), and inspect `internal/prompts/model.go`
for the Go composition DSL.

- Keep branching in Go (`internal/prompts/`) and `{{name}}` substitutions in
  Markdown (`internal/prompts/content/`). Add scenarios in
  `internal/prompts/scenarios/` and multi-event sequences in
  `internal/prompts/situations/`.
- When presenting prompt changes to the user, start `make prompt-editor` in a
  persistent terminal if none is running, open the changed event or situation
  with `go run ./cmd/prompt-editor show --situation <id> --open`, and share the
  URL while keeping the server running.
- Verify with `make check-prompts` and `make test-prompt-editor`.
- **Capability discovery probes** (spends tokens; not in CI):
  `bun scripts/agent-bench/instance/bench.ts --instance <name> --tasks probes`
  (`scripts/agent-bench/README.md`). Add a probe when adding a capability to
  the attn map.
- **Workflow scorecard** (no model calls): driven by
  `.agents/skills/improve-workflow/SKILL.md` (`node scripts/workflow-scorecard.mjs --help`).
