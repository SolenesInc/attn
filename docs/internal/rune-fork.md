# The Rune fork

`native/` builds on attn's own fork, `SolenesInc/rune`: upstream
`anomalyco/rune`'s `dev` with the changes attn needs. Change it whenever that
makes attn simpler or better. Take upstream's changes by merging its `dev`.

**Never open issues, pull requests or discussions on `anomalyco/rune`.**

## Branches and `FORK.md`

- `main`: the fork's trunk. `native/Cargo.toml` pins a commit here, and only
  `scripts/rune-bump` moves it, by fast-forward. Never rebase or force-push
  `main`: every revision an app pinned must stay reachable.
- `main` took the rebuild on upstream `dev` at `b88020484`, one merge commit
  whose tree is the rebuild's and whose first parent is the old `main`,
  `356148e63`. The old ledger, its 182 rows and their code stay reachable there.
- `dev`: a mirror of upstream `dev`. It takes no commits of ours.
- Other apps' branches, such as `lens-fixes`: leave them alone.
- `FORK.md` at the fork root is the ledger. Its "Our changes" table has one row
  per change: what it does, why it lives in Rune, and the tests that fail
  without it. Each test is in backticks: a unit test or module by its path in
  its crate's lib, followed by `(<crate>)` when the crate is not `rune`, or an
  integration test file `crates/<crate>/tests/<target>/<module>.rs` (or
  `<target>.rs`), with `::<test>` to name one test. `(macOS)` or `(Linux)`
  follows a test that runs only there. The introduction to the table states the
  grammar in full. Each commit that `rune-bump` brings to `main`, other than a
  merge or a commit of upstream's `dev`, must change `FORK.md` or have its hash
  named under "Our changes".
- **Union-merge trap:** `.gitattributes` merges `FORK.md` by union, which keeps
  both versions of an edited line. `scripts/rune-bump` rejects duplicate lines;
  collapse any pair into one line on your branch before bumping.

## What goes into the fork

- Adapt attn when upstream offers the same thing under another name or shape.
  Change Rune only where upstream lacks what attn needs.
- Where upstream's behaviour and ours clash, upstream's wins, unless an attn
  test fails without ours.
- Bring an old row back only when attn's build or one of attn's tests needs it,
  or when attn misbehaves in a way the row fixed. Port the row's final form from
  `356148e63`, with its test and its row. Nobody walks the old rows for their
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
2. Add a test that fails without the change, and add or extend its `FORK.md`
   row in the same commit.
3. Run the fork's tests through
   `scripts/test.sh -p rune -p rune-kit -p rune-mermaid -p rune-perf --features rune-kit/markdown,rune-kit/mermaid`.
   Pass `-- --test-threads=1` to the `rune` lib tests.
4. Push the branch, then run from your attn checkout:

   ```sh
   scripts/rune-bump --branch <fork-branch>
   ```

   `rune-bump` merges the branch into `main`, runs every test `FORK.md` names
   and attn's native suite, and pushes `main` only when both pass.
5. Commit the pin move with the attn-side change and land both with `land`.
   Land soon after `rune-bump` pushes `main`, so agents that build against
   `main` meanwhile do not meet a breaking Rune change without attn's side.

To pin a revision already on `main`, run `scripts/rune-bump --rev <rev>`.

## Merge upstream

A sync is the same flow with a branch that merges upstream `dev` into `main`:
resolve the conflicts, re-fit the rows that conflict, and run
`scripts/rune-bump --branch <sync-branch>`. The merge base of `main` and upstream
`dev` says what has been taken, and `scripts/rune-upstream digest` lists what the
next sync brings, by area. The weekly sync runs from
`.agents/skills/rune-upstream-sync`.

Each sync also measures the build's memory. A cold build of the `rune` lib tests
on oma must peak under 16 GB, measured by `rune-build-peak.sh` on seed
`s-34s0yf` (`cargo clean -p rune`, then
`CARGO_INCREMENTAL=0 cargo test -j 8 -p rune --lib --no-run`). Upstream at
`13a562d91` peaked at 12.3 GB. Past 16 GB, stop and bring the user the
measured peak and the options: move generic runtime code behind `RuntimeCore`,
or port the old fork's erasure of `Runtime<S>`.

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
- **Rows for the other platform:** a test marked `(macOS)` or `(Linux)` runs
  only there. `rune-bump` runs the fork's `fork tests` workflow
  (`.github/workflows/fork-tests.yml`) on the new `main` and takes such a test's
  pass from its job on that platform, so a bump waits for a hosted macOS runner.
  The workflow's macOS job sets `RUNE_GUI_TESTS=1`, so the `macos_harness` GUI
  suites run there; a suite passes only when it prints `<suite>: ok`, and one
  that skips does not count.
