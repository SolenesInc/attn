# Rewrite module and surface guides, help, glossary, and CLI labels

Rewrites all module and surface guidance for agents and people (`s-fdy649`, part of plot `s-78wh6z`) so each rule has one home, names match current behavior, and size stays tight (-9.5 KB net across the 15 text files before the `split = true` rebase addition).

## Changes

- **Guides & types**: `internal/modules/{guide,luau,programs,surface}.md`, `internal/modules/attn.d.luau`, `internal/surface/guide.md`, and `blood/surfacegen/{catalog,reference}.blood` -> regenerated `internal/surface/{reference.md,kinds.d.luau,kinds_generated.go}` and `rust/attn-modules/src/surface/catalog_generated.rs`.
- **Catalog help**: `internal/catalog/content/{module,surface,tile}.yaml` -> regenerated CLI help, `args_generated.go`, `agent_tools_generated.json`, and `rust/attn-foundation/src/command/generated.rs`.
- **Docs & glossary**: `docs/internal/glossary.md`, `docs/internal/module-api.md`, `docs/guide/reference/writing-harness-plugins.md`.
- **CLI wording**: `cli/attn/src/commands/module/{mod,show}.rs` (shared schedule wording, `SCHEDULE` column, `none`), `cli/attn/src/commands/surface/mod.rs` (`1 node`), `rust/attnd/modules/src/surface_commands.rs` (`<module>/<data>`).

## Approvals & Review

- Terminal labels and glossary wording approved by Victor in `a-94yxtw` and `a-qf2tze`.
- Reviewed by the Orchestrator of `s-78wh6z` and verified with `verify-prompts` and `verify-docs` (zero findings).

## Checks

- `make check-types` (0 drift), `./scripts/check-agent-docs`, `make check-blood`, `make check-prompts` (82 scenarios + `TestModuleGuides*` + `TestSurfaceGuide*` + `promptreaders`).
- Named tests: `attn_d_luau_declares_every_name_a_module_screen_can_use`, `the_module_guide_s_types_name_every_field_attn_feeds_a_screen`, `the_module_guide_teaches_screens_and_the_types_of_what_they_read`.
