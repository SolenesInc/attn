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
- `main` took the rebuild on upstream `dev` at `b88020484`, one merge commit
  whose tree is the rebuild's and whose first parent is the old `main`,
  `356148e63`. The old ledger, its 182 rows and their code stay reachable there.
- `dev`: a mirror of upstream `dev`. It takes no commits of ours.
- Other apps' branches, such as `lens-fixes`: leave them alone.
- The fork's tests are its ledger. A row, one change the fork carries, lives in
  its code and in the tests that fail without it, and every test the fork adds
  has `fork_` in its path: it sits in a file named `fork_*.rs`, such as a
  `fork_tests.rs` module beside the code, or, inside one of upstream's test
  modules, its function is named `fork_*`. An upstream test that passes
  only because of a fork change is renamed `fork_*` too. The fork's
  `scripts/fork-tests.sh` runs them all; `scripts/fork-tests.sh --list` lists
  them.
- `FORK.md` at the fork root holds no list of changes: it says how the fork
  works, lists upstream's failing tests the fork skips, and records what was not
  carried over.
- Each commit that `rune-bump` brings to `main` and that changes `crates/` must
  add or change a fork test. A merge, a commit of upstream's `dev`, and a refit
  (a commit after a merge of upstream's `dev` that `main` lacks) need none.

## What goes into the fork

- Adapt attn when upstream offers the same thing under another name or shape.
  Change Rune only where upstream lacks what attn needs.
- Where upstream's behaviour and ours clash, upstream's wins, unless an attn
  test fails without ours.
- Bring an old row back only when attn's build or one of attn's tests needs it,
  or when attn misbehaves in a way the row fixed. Port the row's final form from
  `356148e63`, with its test named `fork_`. Nobody walks the old rows for their
  own sake, so a fix that no attn test covers is lost until attn shows the bug
  again.
- When an upstream change takes away something attn relies on and no old row
  gives it back, add the smallest new row that does.
- Put new fork code in a file of its own where Rust allows, such as an inherent
  `impl` in its own module. Upstream splits and moves files constantly, and each
  of our lines in its files conflicts again at the next merge.
- The fork builds and tests macOS and Linux only. Edit Windows, web and iOS code
  by reading; it is not compiled.

## Change Rune and move the pin

Run `scripts/rune-bump --help` for its full behaviour (`RUNE_CLONE` defaults to
`~/projects/rune`).

1. Branch from the fork's `main`.
2. Add a test that fails without the change, with `fork_` in its path, in the
   same commit.
3. Run the fork's tests with `scripts/fork-tests.sh --test-threads=1`.
4. Push the branch, then run from your attn checkout:

   ```sh
   scripts/rune-bump --branch <fork-branch>
   ```

   `rune-bump` merges the branch into `main`, runs the fork's tests here, the
   fork's tests workflow on Linux and macOS, and attn's native suite, and pushes
   `main` only when all pass.
5. Commit the pin move with the attn-side change and land both with `land`.
   Land soon after `rune-bump` pushes `main`, so agents that build against
   `main` meanwhile do not meet a breaking Rune change without attn's side.

To pin a revision already on `main`, run `scripts/rune-bump --rev <rev>`.

A fix goes to `main` this way at any time, in both phases, and never waits for
a sync. The open sync branch merges the new `main` before its next test run.

## Merge upstream

A sync is the same flow with a branch that merges upstream `dev` into `main`:
resolve the conflicts, re-fit the rows that conflict, measure the app's perf
gates at the branch's head, and run
`scripts/rune-bump --branch <sync-branch> --expect <measured head>`, so the
fork's `main` moves only to the revision the gates measured. A refit that makes one of
upstream's tests pass is a fork fix, so rename that test `fork_*`. The merge
base of `main` and upstream `dev` says what has been taken, and
`scripts/rune-upstream digest` lists what the next sync brings, by area. The
weekly sync runs from `.agents/skills/rune-upstream-sync`, one sync at a time.

A test that fails at upstream's `dev` alone, on the same platform, does not
block a sync. The sync lists it under "Upstream's failing tests" in the fork's
`FORK.md`, with the upstream commit and the run that shows it, and the fork's
`scripts/test.sh` skips it. Each sync runs the listed tests again and removes
the ones that pass. The fork fixes a test attn relies on instead of listing it,
and never lists a test whose path contains `fork_`.

Each sync also measures the build's memory. A cold build of the `rune` lib tests
on oma must peak under 16 GB, as `scripts/rune-build-peak <rune-worktree>`
measures it. [Rune syncs](rune-syncs.md) records each sync's peak. Past 16 GB,
stop and bring the user the measured peak and the options: move generic runtime
code behind `RuntimeCore`, or port the old fork's erasure of `Runtime<S>`.

## Traps

- **`[patch.crates-io]` sync:** Cargo ignores a dependency's `[patch]` section,
  so `native/Cargo.toml` repeats Rune's `[patch.crates-io]` entries. If
  `scripts/rune-bump` fails on a mismatch, copy the new entries into
  `native/Cargo.toml` at the currently pinned rev, commit, and rerun.
- **GPU test deadlock:** upstream's `rune` lib tests can hang when they run in
  parallel: one thread holds Rune's `GPU_INIT` lock inside `wgpu_hal`'s
  `set_object_name` while the other GPU tests wait. Run them with
  `-- --test-threads=1`, and never run two GPU test processes at once on one
  machine.
- **The whole suite and macOS:** `rune-bump` runs only the fork's tests on
  oma, so it takes the whole suite, and the fork tests `cfg` leaves out on
  Linux, from the fork's `fork tests` workflow
  (`.github/workflows/fork-tests.yml`), which it starts on the candidate. Each
  job runs the two steps the fork's `scripts/ci.sh` defines, `suite` and
  `fork`, and `rune-bump` reads each step's conclusion and its own lines of
  the job's log. GitHub can find no macOS runner for hours, and cancels a job no
  runner took, leaving it with `runner_id` 0 and no steps (after 15 to 28
  minutes in four runs on 2026-12-04). For that job alone, `rune-bump` runs both
  steps on the MacBook, with each test executable, doctests included, run in its
  macOS VM through cargo's target runner, and stops when the MacBook is
  unreachable. A job that ran and failed, or whose log cannot be read, stops
  `rune-bump`: rerun it, never substitute the VM. The fork's `macos_harness`
  GUI suites run only with `RUNE_GUI_TESTS=1`, which `scripts/ci.sh fork` sets
  on macOS; upstream's GUI suites stay off, as some fail on `macos-15`, so the
  `suite` step prints a fork GUI suite as skipped before the `fork` step runs
  it.
