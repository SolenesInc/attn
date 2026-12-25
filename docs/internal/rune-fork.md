# The Rune fork

`native/` builds on attn's own fork, `SolenesInc/rune`: upstream
`anomalyco/rune`'s `dev` with the changes attn needs. Change it whenever that
makes attn simpler or better. Take upstream's changes by merging its `dev`.

**Never open issues, pull requests or discussions on `anomalyco/rune`.**

## Follow upstream, then go our own way

The fork lives in two phases. In phase 1, Following, a sync merges upstream's
`dev` every week, and [Rune syncs](rune-syncs.md) records what each sync cost
and gave. In phase 2, On our own, nothing merges: the weekly run reads what
upstream changed, and attn ports the changes it wants as fixes. The first line
of [Rune syncs](rune-syncs.md) names the phase. Only the user moves the fork to
phase 2, when a sync passes a limit on the scorecard or at any time. Nothing
diverges on its own.

## Branches and the fork's tests

- `main`: the fork's trunk. `native/Cargo.toml` pins a commit here, and only
  `scripts/rune-bump` moves it, by fast-forward. Never rebase or force-push
  `main`: every revision an app pinned must stay reachable.
- `main` was replaced twice by one merge commit whose tree is the new fork's and
  whose first parent is the old `main`: at `b88020484` (old `main`
  `356148e63`, with the ledger and its 182 rows) and at `c6caef77a` (old
  `main` `ba002a430`), which left in the fork only what attn needs and
  upstream lacks. The old code stays reachable from both.
- `dev`: a mirror of upstream `dev`. It takes no commits of ours.
- Other apps' branches, such as `lens-fixes`: leave them alone.
- Every test the fork adds or changes to guard a fork behavior has `fork_` in
  its path (`fork_*.rs` or `fn fork_*`). Run them with the fork's
  `scripts/fork-tests.sh --test-threads=1` (`--list` lists them).
- `FORK.md` at the fork root holds no list of changes: it says how the fork
  works, lists upstream's failing tests the fork skips, and records what was not
  carried over.

## What goes into the fork

- Adapt attn when upstream offers the same thing under another name or shape.
  Change Rune only where upstream lacks what attn needs.
- Where upstream's behaviour and ours clash, upstream's wins, unless an attn
  test fails without ours.
- Bring an old row back only when attn's build or one of attn's tests needs it,
  or when attn misbehaves in a way the row fixed. Port the row's final form from
  `ba002a430`, or from `356148e63` when it is not there, with its test named
  `fork_`.
- `rune-luau`, which runs tile scripts, is attn's own crate: change it in
  `native/crates/rune-luau`, never in the fork. From the fork it takes only
  Rune and the `luau0-src` whose long built-ins its watchdog can stop.
- Put new fork code in a file of its own where Rust allows, such as an inherent
  `impl` in its own module, so upstream file moves cause fewer merge conflicts.
- The fork builds and tests macOS and Linux only. Edit Windows, web and iOS code
  by reading; it is not compiled.

## Change Rune and move the pin

Run `scripts/rune-bump --help` (`RUNE_CLONE` defaults to `~/projects/rune`):

1. Branch from the fork's `main`, add the fix and a `fork_*` test, run
   `scripts/fork-tests.sh --test-threads=1`, and push the branch.
2. From a rebased attn checkout, run `scripts/rune-bump --branch <fork-branch>`
   (or `--rev <rev>` to pin a revision already on `main`).
3. Commit the pin move with the attn-side change and land promptly with `land`
   so other agents do not meet a breaking Rune change without attn's side.

Fixes go to `main` at any time in both phases and never wait for a sync; an open
sync branch merges the new `main` before its next test run.

## Merge upstream

Driven weekly by `.agents/skills/rune-upstream-sync/SKILL.md` (`scripts/rune-upstream --help`):

- A test that fails at upstream's `dev` alone on the same platform does not
  block a sync: list it under "Upstream's failing tests" in `FORK.md` (with
  upstream commit and failing run) so `scripts/test.sh` skips it, and re-test
  each sync to prune passing entries. Never list a `fork_` test, and fix any
  test attn relies on.
- A cold build of Rune with the crates and features attn uses must peak under
  8 GB (`scripts/rune-build-peak --max-gb 8 <rune-worktree>`); it peaked at
  3.08 GB at `82f6a1db2b`. Past 8 GB, stop and bring the user the measured
  peak and options: find the upstream change that raised it, carry a change that
  brings it down, or wait a week for upstream. Upstream's `rune` lib tests take
  25.8 GB to build, so neither the fork's CI nor `rune-bump` builds them.

## Traps

- **GPU test deadlock:** upstream's `rune` lib tests can hang in parallel
  (`GPU_INIT` lock inside `wgpu_hal::set_object_name`). Run with
  `-- --test-threads=1` and never run two GPU test processes at once on one
  machine.
- **The whole suite and macOS:** after `rune-bump` pushes `main`,
  `.github/workflows/fork-tests.yml` runs `suite` and `fork` (`scripts/ci.sh`)
  on Linux and macOS. GitHub can cancel a macOS job no runner took
  (`runner_id: 0`, zero steps; seen after 15–28 min on 2026-12-04), leaving that
  revision without a macOS run until the next push. The fork's `macos_harness`
  GUI suites run only in `scripts/ci.sh fork` (`RUNE_GUI_TESTS=1`), so the
  `suite` step prints them as skipped before `fork` runs them.
