---
name: rune-upstream-sync
description:
  Use only when the weekly Rune upstream automation starts you, or the user
  asks to move attn to a newer upstream Rune.
---

# Move attn to upstream's Rune each week

attn pins a plain upstream commit of Rune, as
[Rune](../../../docs/internal/rune.md) says. Each weekly run is one sync: move the
pin to upstream's newest `dev`, change attn where Rune changed, measure the app,
and land the pin with a row of [Rune syncs](../../../docs/internal/rune-syncs.md).
Nobody reviews upstream's commits one by one: attn's tests, its screenshots and
the app's perf gates decide.

Your stake is the seed named in the automation's opening message. Each weekly run
comes to you on the same stake, so leave it open between runs.

Build on oma, one Rune build or GPU test at a time, as
`flock ~/.cache/rune-oma.lock <command>`. `scripts/rune-build-peak` takes that
lock itself.

## Start the run

1. Run `git pull --ff-only` in this folder. If this file changed, read it again.
2. Run `git ls-remote origin 'refs/rune-sync/*'`. A ref there is a sync that has
   not landed: finish it from the notes on your stake, and start nothing new this
   week. When it waits for the user's answer to an open ask, leave both open and
   stop.
3. Note the start time on your stake. "Hours to landing" runs from here to the
   landing, across weekly runs.
4. Run `scripts/rune-upstream >digest.txt`. When it lists no commits, note that on
   your stake and stop. Otherwise attach the file with
   `attn seed attach <stake> --path digest.txt --move`.
5. Fill the "regressions on attn's main" cell of the last row in
   `docs/internal/rune-syncs.md`. Find the commit that moved that row's pin with
   `git log -1 --format='%h %cI %s' --grep='^Pin Rune.*upstream dev <its upstream dev>' -- native/Cargo.toml`.
   Search the garden for the seeds planted since then that name that commit, its
   Rune commit or Rune (`attn seed search <commit>`, `attn seed search Rune`).
   Write the count of seeds the Sheriff or review-main planted whose cause is the
   pin move, with their ids. The cell lands with this sync's row.

## Move the pin

1. Make an attn worktree `../attn--rune-sync-<yyyy-mm-dd>` on a new branch from
   `origin/main`, and follow
   [Move the pin](../../../docs/internal/rune.md#move-the-pin) there with
   upstream's `dev` commit from the digest. When attn pins a patch branch, first
   check whether that commit has the change that ends the patch, and carry the
   patch along if not, as
   [When Rune and attn do not fit](../../../docs/internal/rune.md#when-rune-and-attn-do-not-fit)
   says. Commit the pin as `Pin Rune at upstream dev <commit>`.
2. Change attn where the check fails, and read the digest for changed behavior
   that attn relies on. Commit each change with its reason, and run the tests
   that prove it by name.
3. After each step, push your work with
   `git push -f origin HEAD:refs/rune-sync/<yyyy-mm-dd>`. Other machines fetch it
   there, and the next run finds the sync by it.
4. Measure a cold build in a worktree of the new commit in `~/projects/rune`, with
   the command and the limit in [Rune](../../../docs/internal/rune.md#move-the-pin).

A problem in Rune does not hold the week's work up: bring attn as far as it goes
without it, and follow the same section.

## Check what a person sees and feels

A compile and the named tests miss what Rune itself changed. Each check below
found something they had missed.

1. Compare the whole screenshot tour with `origin/main`'s, as
   [Native app](../../../docs/internal/native-app.md) says. Undo in attn each
   change of look you can. For the rest, ask the user with the before and after
   pictures: a change a person can see or feel lands only after they answer.
2. On the MacBook, run the app's perf gates at the sync's commit, as
   [Run the app gates on the MacBook from another machine](../../../docs/internal/perf-testing.md#run-the-app-gates-on-the-macbook-from-another-machine)
   says, with `git fetch origin refs/rune-sync/<yyyy-mm-dd>` in place of
   `git fetch origin main`.
3. Run the Mac scenarios that cover what the sync touched, by name, against the
   same install, from `app/`. No other check sees what macOS draws itself, such as
   a browser tile's page. Never run the whole matrix:

   ```sh
   ATTN_HARNESS_INSTANCE=<instance> node scripts/real-app-harness/<scenario>.mjs
   ```

   Run a scenario that fails at `origin/main` too. One that passes there and fails
   here blocks the pin until you fix it.
4. Compare idle CPU, footprint at rest and launch with the last row in
   `docs/internal/rune-syncs.md`. When one is worse, run the gates again in the
   same terminal at `origin/main`.

The pin is blocked when its best run of a number is worse than `origin/main`'s
worst run of it, or when a `rest` sample counts a `displayLink`, a `timer` or a
`gpuSubmit` that attn causes. A `metalHeapPurge` is Apple's driver and blocks
nothing.

## Land the pin with its row

1. Rebase onto `origin/main`. When attn's own changes under `native/` moved past
   the commit the gates measured, run the gates again.
2. Add the sync's row to `docs/internal/rune-syncs.md` and commit it with the
   regressions cell.
3. Land with `land`, as the `land-on-main` skill says. Its gate runs attn's whole
   native suite. When a test fails, read what Rune changed, fix attn, and run that
   test by name before you land again.
4. Delete the sync's ref with `git push origin :refs/rune-sync/<yyyy-mm-dd>`.

## Tell the user

Tell the user once per sync, about your stake. When the pin landed, use
`attn tell` with the subject "Rune moved to upstream <commit>". Say what a person
notices, what you changed in attn and why, how speed and memory compare, and which
patch branch attn still needs. Link the digest and add the last four rows of
`docs/internal/rune-syncs.md`.

When the build peak, the perf gates, a scenario or a problem in Rune blocks the
sync, use `attn ask` instead. Name what blocked it, what you measured and tried,
and what the choices are: patch Rune, or skip this week. When the user skips, land
a row under "Stopped syncs" in `docs/internal/rune-syncs.md` and delete the sync's
ref.

## Clean up

Note upstream's commit, attn's landed commit and the row on your stake. Then
remove what this sync made on every machine it used, once no build runs in it:

- the Rune worktree, with `git -C ~/projects/rune worktree remove <path>`, and each
  attn worktree the same way, which takes its `native/target` along
- its build folders outside a worktree, such as one named in `CARGO_TARGET_DIR`
- the instance the gates and scenarios ran on, with
  `./attn instance clean <instance>`
