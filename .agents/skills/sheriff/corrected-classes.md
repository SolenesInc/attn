# Corrected failure classes

Check this file only when the exact same failure mechanism has repeated on
`main` and you are deciding whether to plant a
[Correction](../../../internal/prompts/content/skills/attn-workflow/references/correction.md)
seed.

## Fast-landing boundary

- Plant a Correction seed only when a fix prevents the class with **no
  meaningful time added to normal landings**: a product fix, a test or harness
  fix, a CI fix, a compile or lint check, or a test in `scripts/landing-tests`
  that runs in seconds.
- Do not plant a Correction seed when catching the class before push would slow
  down most landings (for example, running untouched scenarios or extra
  cross-platform test suites on every push). Repair those breaks as they happen.
  - **Precedent (`s-fyn95b`, 2026-11-20)**: a product change to shared code
    alters what an untouched scenario expects and fails on `main` (such as
    `060f446b9` restyling the close-desktop dialog and failing
    `native-close-desktop`). Every rule that caught shared-code scenario breaks
    added minutes to native landings, and the user declined that cost.

When a repeating class passes this boundary, plant the Correction seed with
`seed_plant` and `discovered_from: "<failure seed>"`, state the fast-landing
constraint in the seed body (and name the broken guard if the class is listed
below), and send the seed to the chief with
`seed_send_to_chief({seed: "<seed>"})`.

## Guarded classes

If a failure belongs to a class below, the guard did not hold.

| Class | Instance | What prevents it |
|---|---|---|
| A package host a job is not testing turns App acceptance red | Run `41902160029`, shard 2/10: `apt download exceeded 300s`, no test failed | `setup-linux-app-deps`: jobs install a frozen apt layer with network sources removed. The layer is a workflow artifact, which the Actions cache limit cannot evict, and the build job publishes it again before it expires. Only the build jobs and Native reach the mirror, when neither their run nor a run on main has published the layer |
| A landing adds or changes a scenario that passed only on the author's Mac and fails on Linux CI | `729fdd236`, `SHELF-MOVES`: `the active tile sits at the end of the screen` | `scripts/land-linux.sh`: `land` (via `scripts/land-gate.sh`) runs each added or changed catalog scenario on Linux before pushing |
| A scenario leaves a home setting changed and breaks a later scenario in its shard | `68c6748f8`, `NATIVE-SESSION-CREATION`: `native-settings` left `projects_directory` set | `run-serial-matrix.mjs` restores every stored home setting a scenario changed through the daemon and fails the scenario when a restored value differs |
| A native test passes on Linux and fails on macOS | `56bc85c94`, `shelf_peek`: `at (800.0, 600.0) the shelf keeps the cap over the columns after the screen` | One platform value: the wire suite acts as a Mac on every host through `rune::Platform` (`RUNE_PLATFORM=linux` for CI's Linux run). Repository fonts: no installed font loads in a wire test. `scripts/native-host-reads` in `make check-native` fails on a host read outside the OS files `native_macos` lists |
| A wire test expects a Mac's words or keys and fails only in CI's "Wire suite acting as Linux" | `ab32a5751`, `fix_with_an_agent_hands_the_list_to_a_new_agent_or_a_member_and_shows_its_work_on_the_list`: `Starts on this Mac with this list` | `scripts/native-wire-as-linux`: `land` (via `scripts/land-gate.sh`) runs the tests of each wire test file the landing changes acting as Linux |
| A path loses its machine before a filesystem lookup | `028fc6ce9` fixed the home's probes of outpost worktrees. `ce7a3ec85` passed a home symlink resolver to Garden for saved outpost paths. | Use the path's machine for symlink resolution. |
| A ledger that restates what the code and the tests say grows without bound | The Rune fork's `FORK.md`: 147,168 bytes and 182 rows before the rebuild (fork `356148e63`), then 6,565 to 110,411 bytes in four days (`602f163cd` to `b5ea99ec5`) | The fork's tests are its ledger: `FORK.md` has no table, and `scripts/rune-bump` runs every test whose path contains `fork_` and refuses a commit to `crates/` that adds or changes none |
| A wire or stack test ends while a fake agent is still starting, and teardown fails the agent's launch report | `182615e00`, `TestAReturnCopiesASourceThatChangedSinceTheSaveAndSaysSo`: `fake codex ... failed to launch: ... dial unix .../t-....sock: connect: no such file or directory` | `testworld.World.FinishLaunches`, run first by the cleanup that stops each world's daemon (`world.end` in `internal/daemon/world_test.go`, `Stack.end` in `internal/testworld/stack.go`): it waits until every fake agent that has booted has reported to a live daemon, and no fake agent boots or resumes after it |
| Native code that only macOS calls passes `land` on a Mac and fails clippy (`dead_code`) on CI's Linux Native job | `5e0306e68`, `browser/permissions.rs`: `` function `origin` is never used `` | `scripts/native-clippy-on-linux`: `land` (via `scripts/land-gate.sh`) runs the clippy of CI's Linux Native job on GitHub when a native landing comes from a Mac. The check is best effort, so a landing with no verdict in time goes through ([Land](../land-on-main/SKILL.md#land)) |
| A `cli/` change passes `land` and fails clippy on CI's CLI jobs | `2113370ce`, `cli/attn/src/commands/home.rs`: 8 errors, such as `` `format!(..)` appended to existing `String` `` | `make check-cli` runs the CLI job's fmt and clippy commands, and `scripts/land-gate.sh` runs it when a landing changes `cli/` |
| A landing changes a prompt, a guide page or the catalog, and a test in a crate or package it does not touch holds a recorded copy of the words | `e2cc5b18d8`, `attn-adapters` `a_launch_runs_the_command_that_go_runs`; `8f17431bbe`, `attn-asks` `reading::reading` | The groups `recorded-prompts`, `recorded-pages` and `catalog` in `scripts/landing-tests` run the Rust tests that compare such a recording, and the test that runs every catalog command. When a new test records such words, add it to its group. A Go test reads the words from their file (`approvedText`) instead of quoting them |
| A landing changes how modules run and breaks a module test it does not touch | `83c2e9e780`, `TestModulesInExamplesBrowseFilesAndShowATableThroughTheirTiles`: the program `is not running` | The group `modules` in `scripts/landing-tests` runs every `TestModules…` when `rust/attnd/modules/` changes |
| A daemon test that needs `attn-module-check` passes in a gate that built it for other tests, and fails in CI's `Daemon` jobs, which do not have it | `18c92c6216`, `TestDeclarativePluginModuleStartsProgramsKeepsExecBitsAndStopsOnUpdateOrDisable`: `attn-module-check is not installed beside attnd` | The test world gives the checker only to tests named `TestModules…`, the ones that CI runs with it, and `requireModuleChecker` fails any other |
| A test writes a program that it then runs, and Linux refuses it with `text file busy`, because a process that another test started holds the file open for writing | `df14d46ba8`, `attn-adapters` `a_one_shot_with_a_schema_runs_its_own_codex`; `bb5df6b7b5`, the same in Go | One way to write a program: `attn_test_programs::write_program` in Rust and `fakeagent.WriteExecutable` in Go. `make lint-harness` refuses Rust code that writes a path with `fs::write` or `File::create` and makes it executable with `fs::set_permissions`, or that runs `chmod`. `scripts/testlint` in `make lint-go` refuses `os.WriteFile`, `os.OpenFile` and `os.Chmod` of a program in Go tests. Neither sees a mode set on the open file or in Rust's `OpenOptions`, a program that a test copies with `fs::copy`, or one that a Go helper writes and its caller makes executable by a path in a variable |
| A lint begins to read more of the repository while another landing is in its gate, and that landing breaks it | `e6f48d3b77`, `make lint-harness`: a new file names `opencode` | `scripts/land-recheck.sh` runs `make lint-harness` again when `scripts/harnesslint` changed since the gate's base |
