# Remove watched module folders, `ModuleFolderEvent`, and `ScreenProblem.fix`

Seed: `s-kr87cw` (Slice 1 of plot `s-9tnsqg`, under `s-78wh6z` / `s-m4nrce`).

## What changed

- **Pure versioned module store**: Removed watched home module folders, OS folder watchers (`rust/attnd/modules/src/module_folders.rs`, `rust/attnd/state/src/modules/module_folders.rs`), folder-taking (`rust/attn-modules/src/modules/take.rs`), and dead Go store files (`internal/modules/{folder,store,take,versions,programs}.go` and their tests). Legacy `<data>/modules/<profile>/<name>/` folders are preserved untouched across startup, push, undo, restore, and remove.
- **Local `module new`**: `attn module new <name> [--to <folder>]` now writes starter files locally (home and outpost, CLI and tool) without registering the module until `attn module push <folder>`.
- **Wire protocol & native app**: Removed `ModuleFolderEvent`, `ScreenProblem.fix`, `Address::ModuleSource`, `is_module_source`, `ModuleResult`, `Module.{folder,changed}`, `Version.ran`, `History.{shipped,writing}`, `MakerKind::Folder`, and dead `terminal::links::open_path`. Load problems (`ModuleProblemsEvent`) only exist when no version runs and are cleared by `ModuleSourceEvent` / `ModuleSourcesEvent` / `ModuleRemovedEvent`; running screens show only script errors.
- **Docs, catalog, guides, and tests**: Updated CLI/tool catalog YAML, embedded module guides (`internal/modules/*.md`), and `.agents/skills/drive-attn/features/{modules.md,modules.drive,markdown.md}` to approved copy (`a-t4kz0z`). Ported module store, program, screen-report, unfinished-command, and document-profile integration coverage to `rust/attn-testworld` and `rust/attn-modules`.

## Verification

- `attn-testworld`: 24/24 passed (`module_api`, `plugin_modules`, `module_data`, `module_screen_reports`, `module_unfinished_command`, `module_programs`, `document_profile`, `module_store`)
- Native `attn-app --test wire -- module_problems`: 5/5 passed
- Native `attn-tile --test screens -- check_rejects_broken_luau_scripts_with_file_line_and_reason`: 1/1 passed
- `rust/attn-modules` (6 named store/API/hash/mode/migration tests) and `rust/attn-documents` (42/42): passed
- Go `internal/daemon` (`TestModule*`, `TestDocument*`) and `cmd/attnd` (`TestAnAgentOnAnotherMachineChangesAModuleWithPullAndPush`, `TestAModuleScreenShowsAnOutpostsFileFromThere`): passed
- Paired planted-bug proof confirmed all 6 planted bugs failed both the Rust ports and the deleted Go originals (`c184-planted-bugs.txt` on `s-kr87cw`)
- `make check-types`, `make lint-harness` (0 violations), `make lint-go`: all exit `0`
- Live isolated instance (`c186-kr87cw`): verified local `module new`, `push`, `pull`, `undo`, `restore`, `remove`, `ls`, `show`, untouched legacy home folders, and clean teardown (`c186-live-instance.txt`)

## Review

- Ran 4 independent pre-landing reviewers: Adversarial Correctness (no findings), Adversarial Surface (no findings), `verify-prompts` + `verify-docs` (fixed 4 confirmed findings; glossary update deferred to `s-fdy649`), and `verify-tests` (fixed 5 confirmed findings).
- Orchestrator of `s-78wh6z` read the full diff and confirmed all 5 follow-up corrections (single clearing mechanism for load problems, unloaded-only load-problem notices, removed unused `_state` param in `editor_tile_reads`, `attn_test_programs::write_program`, and removed inline `//` comments in `module_store.rs`) as well as `C184`, `C185`, and `C186`.
