---
name: rune-upstream-sync
description:
  Use only when the weekly Rune upstream automation starts you, or the user
  asks to merge upstream Rune into attn's fork.
---

# Merge upstream Rune into the fork each week

attn's Rune fork (`SolenesInc/rune`) follows upstream by merging upstream
`dev` into the fork's `main` through a branch, as
[The Rune fork](../../../docs/internal/rune-fork.md) says. Each weekly run is
one sync: you merge, carry the fork's rows across, measure what the sync cost
and gave as a row of [Rune syncs](../../../docs/internal/rune-syncs.md), and
land attn's pin with that row. Nobody reviews upstream's commits one by one:
the pin moves when the fork's tests, attn's native suite and the app's perf
gates pass.

Never open an issue, a pull request or a discussion on `anomalyco/rune`, and
never comment there.

Your stake is the seed named in the automation's opening message. Each weekly
run comes to you on the same stake, so leave it open between runs.

Run on oma. Run one Rune build or GPU test at a time there, as
`flock ~/.cache/rune-oma.lock <command>`. `scripts/rune-build-peak` takes
that lock itself. So does `scripts/rune-bump`, so run it bare: inside `flock`
on the same file it waits forever. Mind the other
[traps](../../../docs/internal/rune-fork.md#traps).

## Start the run

1. Run `git pull --ff-only` in this folder. If this file changed, read it
   again.
2. Read the first line of `docs/internal/rune-syncs.md`. On
   `Phase: Following`, go on. On `Phase: On our own`, merge nothing: this
   skill has no phase 2 run yet, so tell the user that with `attn tell` and stop. On
   anything else, stop and tell the user that the phase cannot be read.
3. Run `attn ask list`. If an open ask is waiting for recovery direction
   after the fork's `main` moved, stop and leave the ask open. Otherwise close
   last week's open ask with
   `attn ask close <id> -m "This week's sync replaces it"`.
4. Fill the "regressions on attn's main" cell of the last row of Pinned
   syncs in `docs/internal/rune-syncs.md`. Find the commit that moved that
   row's pin with `git log -1 --format='%h %cI %s' --grep='upstream dev <its upstream dev>' -- native/Cargo.toml`.
   Search the garden for the seeds planted since then that name that commit,
   its Rune revision or Rune (`attn seed search <commit>`,
   `attn seed search Rune`). Write the count of seeds the Sheriff or
   review-main planted whose cause is the pin move, with their ids. The cell
   lands with this sync's row.
5. Look for an open sync: a `sync-<yyyy-mm-dd>` branch on the fork whose date
   has no row in `docs/internal/rune-syncs.md` on attn's `origin/main`. A
   sync is done when its row lands under "Pinned syncs" or "Stopped syncs".
   Follow [Tell the user](#tell-the-user) to close a stopped sync.

   ```sh
   git fetch origin main && git -C ~/projects/rune fetch origin
   for b in $(git -C ~/projects/rune for-each-ref --format='%(refname:lstrip=3)' 'refs/remotes/origin/sync-*'); do
     git show origin/main:docs/internal/rune-syncs.md | grep -q "^| ${b#sync-} |" || echo "$b"
   done
   ```

   One sync is open at a time. If one is open, finish it and merge nothing new
   this week. Read its notes on your stake, and make or reuse its worktree with
   `git -C ~/projects/rune worktree add ~/projects/rune--sync-<yyyy-mm-dd> sync-<yyyy-mm-dd>`.
   If the fork's `main` already contains the branch, `rune-bump` moved it and
   the landing did not finish: go on at [Land the pin with its row](#land-the-pin-with-its-row).
   Otherwise go on at [Test the branch](#test-the-branch). With no open sync,
   start a new one.

## Merge upstream on a new branch

1. Note the start time on your stake. The sync's "hours to landing" runs from
   here to the landing, across weekly runs.
2. Run `scripts/rune-upstream digest >digest.txt`. When it lists no commits,
   note that on your stake and stop. Otherwise run
   `scripts/rune-upstream scorecard >scorecard.txt` (`scripts/rune-upstream
   --help` describes both) and attach both files to your stake with
   `attn seed attach <stake> --path <file> --move`.
3. Make a Rune worktree on a new branch from the fork's `main`, named for
   today, and merge upstream's `dev` into it:

   ```sh
   git -C ~/projects/rune worktree add -b sync-<yyyy-mm-dd> ~/projects/rune--sync-<yyyy-mm-dd> refs/rune-upstream/fork/main
   cd ~/projects/rune--sync-<yyyy-mm-dd>
   git merge --no-commit refs/rune-upstream/upstream/dev
   ```

4. Resolve each conflicted file (`git diff --name-only --diff-filter=U`):
   - A file the fork changed and upstream changed: take upstream's version
     with `git checkout --theirs <file>`, then write the fork's lines back at
     upstream's new anchors. `git diff <merge-base> refs/rune-upstream/fork/main -- <file>`
     shows the fork's lines. Writing them by hand is faster than editing
     conflict markers.
   - A file the fork deleted, such as upstream's own workflows: keep it
     deleted with `git rm <file>`. Delete any workflow upstream added under
     `.github/workflows` too: the fork runs only its own.
   - A file upstream moved or split: put the fork's lines where upstream's code
     now lives. Where Rust allows, put them in a file of the fork's own, such
     as an inherent `impl` in its own module, so the next merge does not
     conflict there again.
5. Settle each row whose code the merge touched, by the rules in
   [What goes into the fork](../../../docs/internal/rune-fork.md#what-goes-into-the-fork).
   To drop a row that upstream now covers, delete its code and its `fork_`
   tests, and move attn to upstream's name for the same thing.
   Write down each row you drop and each clash, with the upstream commit
   behind it.
6. Check that the crates the fork tests build, fix what fails, commit the
   merge, and push the branch. The commit message names upstream's `dev`
   commit.

   ```sh
   flock ~/.cache/rune-oma.lock cargo check -p rune -p rune-kit -p rune-mermaid --tests --features rune-kit/markdown,rune-kit/mermaid
   git commit -m "Merge upstream dev $(git rev-parse --short=9 refs/rune-upstream/upstream/dev) into main"
   git push origin sync-<yyyy-mm-dd>
   ```

## Test the branch

1. Merge the fork's `main` into the branch, as
   [Change Rune and move the pin](../../../docs/internal/rune-fork.md#change-rune-and-move-the-pin)
   asks: run `git fetch origin && git merge origin/main`, resolve, and push.
2. When the branch is finished, run the fork's own workflow on it once, on Linux
   and macOS, and go on with the next sections while it runs:

   ```sh
   gh workflow run fork-tests.yml --repo SolenesInc/rune --ref sync-<yyyy-mm-dd>
   gh run list --repo SolenesInc/rune --workflow fork-tests.yml --branch sync-<yyyy-mm-dd> --limit 1
   ```

   Note on your stake how long the Linux and macOS jobs take. When one takes
   more than 20 minutes, tell the Chief, with its slowest step. When GitHub gives
   the macOS job no runner, note on your stake when the wait starts and ends.
   Those hours are the row's "hours waiting for a Mac".
3. For each failing test, find out whether it fails at upstream's `dev` alone,
   on the same platform. Make a branch `probe-upstream-<dev commit>` from
   upstream's `dev` commit with one commit: a
   `.github/workflows/fork-tests.yml` that runs only the failing tests on
   `ubuntu-24.04` or `macos-15`, with the crate and feature arguments of the
   fork's `scripts/ci.sh suite` and `-- --test-threads=1 --exact <test>...`, three times
   when the test may depend on timing. `probe-upstream-40eb4ae5b` on the fork
   is an example. Push it and run it as in step 2.
   - It fails there too: list it, or fix it, by the rule in
     [Merge upstream](../../../docs/internal/rune-fork.md#merge-upstream). A
     listed row cites the probe's run.
   - It passes there: the merge broke it. Fix it. Count it in "red tests the
     merge caused".

   Fix from the log of the run and check each fix with the named tests that
   failed. Run the workflow again only when every fix is pushed, never to see
   whether it passes this time.
4. Run the listed tests again, on both platforms:

   ```sh
   gh workflow run fork-tests.yml --repo SolenesInc/rune --ref sync-<yyyy-mm-dd> -f upstream_red=true
   ```

   Remove the row of each test the run reports as `passes again` or
   `did not run`, and push.

## Measure the build's memory

Measure a cold build of Rune, as attn builds it, against the limit in
[Merge upstream](../../../docs/internal/rune-fork.md#merge-upstream):

```sh
scripts/rune-build-peak --max-gb 8 ~/projects/rune--sync-<yyyy-mm-dd>
```

Note `peak_anon_GB`. If it exits non-zero (over the limit), stop and take the
measured peak and the options from `docs/internal/rune-fork.md` to
[Tell the user](#tell-the-user).

## Run the app's perf gates at the new pin

The pin moves only when the app at the new pin is no worse at rest than at the
last pin. Measure before `rune-bump` moves the fork's `main`: once `main`
holds the sync, every fix's pin carries it too. `rune-bump` fast-forwards
`main` to a branch that holds it, so the sync branch's head is the new pin.

1. Make an attn worktree on a new branch from `origin/main`, and point
   `native/` at the sync branch's head:

   ```sh
   git fetch origin main
   git worktree add -b rune-sync-<yyyy-mm-dd> ../attn--rune-sync-<yyyy-mm-dd> origin/main
   cd ../attn--rune-sync-<yyyy-mm-dd>
   old=$(grep -oE 'rev = "[0-9a-f]{40}"' native/Cargo.toml | head -1 | cut -d'"' -f2)
   new=$(git -C ~/projects/rune rev-parse origin/sync-<yyyy-mm-dd>)
   perl -pi -e "s/$old/$new/g" native/Cargo.toml
   (cd native && flock ~/.cache/rune-oma.lock cargo check --workspace --tests)
   ```

   When the check fails because upstream renamed or reshaped what attn calls,
   adapt attn and commit the change. Then commit the pin with
   `git commit -m "Try Rune <new>" native/Cargo.toml native/Cargo.lock`, and
   push it where the Mac can fetch it without making a branch:
   `git push -f origin HEAD:refs/rune-sync/<yyyy-mm-dd>`. The gates measure
   that commit: the sync's Rune revision with its attn adaptations. Note both
   on your stake.
2. Run the gates at that commit on the MacBook, as
   [Run the app gates on the MacBook from another machine](../../../docs/internal/perf-testing.md#run-the-app-gates-on-the-macbook-from-another-machine)
   says, with `git fetch origin refs/rune-sync/<yyyy-mm-dd>` in place of
   `git fetch origin main`. Run them once per sync. If the Mac is asleep,
   count the wait in "hours waiting for a Mac".
3. Run the Mac scenarios that cover what the merge touched, by name, against
   the same install, from `app/`. Never run the whole matrix:

   ```sh
   ATTN_HARNESS_INSTANCE=<instance> node scripts/real-app-harness/<scenario>.mjs
   ```

   No other check sees what macOS draws itself, such as a browser tile's page.
   Run a scenario that fails at `origin/main` too. One that passes there and
   fails here blocks the pin until you fix it.
4. Compare idle CPU, footprint at rest and launch with the last row of
   Pinned syncs in `docs/internal/rune-syncs.md`. When one is worse, run the
   gates again in the same terminal at `origin/main`, the last pin.
5. The pin is blocked when the new pin's best run of a number is worse than
   the last pin's worst run of it, or when a `rest` sample counts a
   `displayLink`, a `timer` or a `gpuSubmit` that attn causes. A
   `metalHeapPurge` is Apple's driver and blocks nothing. When the pin is
   blocked, take both pins' runs to [Tell the user](#tell-the-user).

## Move the fork's main

Drop the trial pin with `git reset --hard HEAD~1`, keeping the adaptations you
committed before it, and run `rune-bump` from the attn worktree with the Rune
revision you measured:

```sh
scripts/rune-bump --branch sync-<yyyy-mm-dd> --expect <measured Rune commit>
```

`rune-bump` runs the fork's tests on this machine and attn's native suite, and
pushes the fork's `main` only when both pass and the new `main` is the
revision you measured. It does not run the fork's tests workflow: the run in
[Test the branch](#test-the-branch) proved the whole suite on Linux and macOS at
that revision. A sync that passes them and the perf gates moves the fork's
`main` without asking anyone.

- When `rune-bump` stops because the fork's `main` has commits the branch
  lacks, or its push fails because `main` moved, drop the pin move with
  `git checkout -- native/Cargo.toml native/Cargo.lock`, merge the new `main`
  into the sync branch and run its workflow again, as
  [Test the branch](#test-the-branch) says. Then measure the new head again:
  repeat
  [Run the app's perf gates at the new pin](#run-the-apps-perf-gates-at-the-new-pin)
  in this worktree, from its `old=` line.
- When attn's native suite fails, drop the pin move the same way, adapt attn
  and commit the change. The app you measured has changed, so measure again
  the same way before you run `rune-bump` again.
- When `rune-bump` stops because this worktree lacks attn's `origin/main`,
  rebase it onto `origin/main` and run `rune-bump` again.
  [Land the pin with its row](#land-the-pin-with-its-row) measures the gates
  again when `native/` changed.

Note on your stake the fork's `main` that `rune-bump` pushed. Commit the pin
move with
`git commit -m "Pin Rune <fork main>, its sync with upstream dev <dev commit>"`.

## Land the pin with its row

1. If you resume after the fork's `main` moved without the attn landing,
   make the attn worktree on a new branch from `origin/main` and read its pin
   with `grep -oE 'rev = "[0-9a-f]{40}"' native/Cargo.toml | head -1`. If
   `git -C ~/projects/rune merge-base --is-ancestor <noted> <pin>` exits 0,
   attn already pins the fork's `main` noted on your stake or a newer one.
   Keep that pin. If the check exits with anything but 0 or 1, fetch the
   missing commit and run the check again. On 1, cherry-pick the adaptations
   from `refs/rune-sync/<yyyy-mm-dd>`, every commit on it after `origin/main`
   but the trial pin. Pin the noted commit with
   `scripts/rune-bump --rev <noted>` and commit the pin move.
2. Check that the gates measured the app you are about to land.

   ```sh
   git fetch origin refs/rune-sync/<yyyy-mm-dd>
   git diff --quiet FETCH_HEAD HEAD -- native
   ```

   If the diff is not empty, rerun the gates at `HEAD`, pushed to
   `refs/rune-sync/<yyyy-mm-dd>` as before. Apply the same blocking rule as
   [the first run](#run-the-apps-perf-gates-at-the-new-pin). If the gates
   block, stop and go to [Tell the user](#tell-the-user). Otherwise take the
   row's perf cells from the rerun.
3. Add the sync's row to Pinned syncs in `docs/internal/rune-syncs.md`.
   Measure each column as the file says. Commit the row with the regressions
   cell from [Start the run](#start-the-run). Each pin lands with its row.
4. Land the branch with `land`, as the `land-on-main` skill says. Land soon
   after `rune-bump` pushes the fork's `main`.
5. Delete the trial pin's ref with `git push origin :refs/rune-sync/<yyyy-mm-dd>`.

## Tell the user

Tell the user once per sync, about your stake. When the pin landed, use
`attn tell`:

```sh
attn tell --seed <stake> --subject "Rune synced to upstream <dev commit>" <<'NEWS'
attn now pins Rune `<fork main>`: upstream's `dev` through `<dev commit>`,
<n> commits. The digest by area is [digest.txt](<path on the stake>).

- Rows dropped because upstream now covers them: <row, upstream commit>
- Clashes: <row, upstream commit, which behaviour won and why>
- Upstream's failing tests listed and removed: <test, platform>

<the header and the last four rows of Pinned syncs in docs/internal/rune-syncs.md>
NEWS
```

In two cases, send the same text with `attn ask` instead, and add a question:

- Pinned syncs has three rows or more and the Limits section of
  `docs/internal/rune-syncs.md` sets none: propose a limit for each column,
  set past the worst of the rows so that a healthy sync never reaches it. When
  the user answers, land the limits in that section.
- The new row passes a limit: show the rows side by side and ask whether to
  keep following upstream or move the fork to phase 2. When the user chooses
  phase 2, land `Phase: On our own` as the first line of
  `docs/internal/rune-syncs.md`.

When a test you cannot fix, the build peak, or the perf gates block the sync,
fetch the fork's `main` and check whether it contains the sync branch's head.
Ask the user what to do. Name the branch, what blocked it, and what you
measured or tried.

- If the fork's `main` contains the sync, give the user its revision, attn's
  current pin, and the trial ref and revision you measured. Keep the pin and
  scorecard recovery open and stop here until the user directs recovery.
- If the fork's `main` lacks the sync, wait for the user's answer. If the
  user chooses to skip, refresh the fork's `main` and check again. If it
  still lacks the sync, land the row under "Stopped syncs" in
  `docs/internal/rune-syncs.md` to close the sync. If the sync reached the
  fork's `main` while you waited, follow the recovery case above.

After the sync's row lands, note upstream's `dev` commit, the fork's `main`,
attn's landed commit, and the row on your stake. Then remove what this sync made
on every machine it used, once no build runs in it:

- the Rune worktree, with
  `git -C ~/projects/rune worktree remove ~/projects/rune--sync-<yyyy-mm-dd>`,
  and each attn worktree the same way, which takes its `native/target` along
- its build folders outside a worktree, such as one named in `CARGO_TARGET_DIR`
- the instance the gates and scenarios ran on, with
  `./attn instance clean <instance>`
