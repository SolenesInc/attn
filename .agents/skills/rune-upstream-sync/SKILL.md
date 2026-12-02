---
name: rune-upstream-sync
description:
  Use only when the weekly Rune upstream automation starts you, or the user
  asks to merge upstream Rune into attn's fork.
---

# Merge upstream Rune into the fork each week

attn's Rune fork (`SolenesInc/rune`) takes upstream's changes by merging
upstream `dev` into the fork's `main` through a branch, as
[The Rune fork](../../../docs/internal/rune-fork.md) says. Each week you run
that merge, carry the fork's rows across it, and land attn's pin on the result.
Nobody reviews upstream's commits one by one: the pin moves only when every
test `FORK.md` names and attn's native suite pass.

Never open an issue, a pull request or a discussion on `anomalyco/rune`, and
never comment there.

Your stake is the seed named in the automation's opening message. Each weekly
run comes to you on the same stake, so leave it open between runs.

Run on oma. Mind the traps in [The Rune fork](../../../docs/internal/rune-fork.md#traps),
above all the GPU test deadlock: run one test command at a time.

## Read what the sync brings

1. Run `git pull --ff-only` in this folder. If this file changed, read it
   again.
2. Run `attn ask list`. Close last week's ask if it is still open:
   `attn ask close <id> -m "This week's sync replaces it"`.
3. Note the time: the sync's wall time runs from here to the landing.
4. Run `scripts/rune-upstream digest >digest.txt`. It fetches upstream's `dev`
   and the fork's `main` into the Rune clone at `~/projects/rune`, and lists
   each upstream commit since their merge base with its changelog entries.
   Attach the file to your stake with
   `attn seed attach <stake> --path digest.txt --move`. When the digest lists no
   commits, note that on your stake and stop.

## Merge upstream on a branch

1. Make a Rune worktree on a new branch from the fork's `main`, named for
   today, and merge upstream's `dev` into it:

   ```sh
   git -C ~/projects/rune worktree add -b sync-<yyyy-mm-dd> ~/projects/rune--sync-<yyyy-mm-dd> refs/rune-upstream/fork/main
   cd ~/projects/rune--sync-<yyyy-mm-dd>
   git merge --no-commit refs/rune-upstream/upstream/dev
   git diff --name-only --diff-filter=U | wc -l
   ```

   Note the count of conflicted files.
2. Resolve each conflicted file:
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
3. Settle each row whose code the merge touched, by the rules in
   [What goes into the fork](../../../docs/internal/rune-fork.md#what-goes-into-the-fork).
   To drop a row that upstream now covers, delete its code, its tests and its
   line in `FORK.md`, and move attn to upstream's name for the same thing.
   Write down each row you drop and each clash, with the upstream commit
   behind it.
4. Check that the crates the fork tests build, fix what fails, and commit the
   merge. Its message names upstream's `dev` commit.

   ```sh
   cargo check -p rune -p rune-kit -p rune-mermaid --tests --features rune-kit/markdown,rune-kit/mermaid
   git commit -m "Merge upstream dev $(git rev-parse --short=9 refs/rune-upstream/upstream/dev) into main"
   ```

## Measure the build's memory

Measure a cold build of the `rune` lib tests in the worktree with
`rune-build-peak.sh`, attached to seed `s-34s0yf` (its folder is
`artifact_dir` in `attn seed show s-34s0yf --json`):

```sh
cargo clean -p rune
bash <artifact_dir>/rune-build-peak.sh "$PWD" cargo test -j 8 -p rune --lib --no-run
```

Note `peak_anon_GB`. If it passes the limit in
[Merge upstream](../../../docs/internal/rune-fork.md#merge-upstream), stop: ask
the user with the measured peak and the options that section names, and do not
move the pin.

## Test the branch and move the pin

1. Push the branch to the fork: `git push origin sync-<yyyy-mm-dd>`.
2. Run the fork's own workflow on it, on Linux and macOS, and wait for it:

   ```sh
   gh workflow run fork-tests.yml --repo SolenesInc/rune --ref sync-<yyyy-mm-dd>
   gh run list --repo SolenesInc/rune --workflow fork-tests.yml --branch sync-<yyyy-mm-dd> --limit 1
   gh run watch --repo SolenesInc/rune --exit-status <run-id>
   ```

   The fork's `main` stays green. When a test fails, check whether it also
   fails on upstream's `dev` alone. Fix a failure the merge caused. Fix a
   failure upstream shipped in a new fork row with its test, when the fix is
   small. Otherwise the sync stays red: ask the user, and do not move the pin.
   Push each fix to the branch and run the workflow again.
3. Make an attn worktree on a new branch from `origin/main`, and run
   `rune-bump` from it:

   ```sh
   git fetch origin main
   git worktree add -b rune-sync-<yyyy-mm-dd> ../attn--rune-sync-<yyyy-mm-dd> origin/main
   cd ../attn--rune-sync-<yyyy-mm-dd>
   scripts/rune-bump --branch sync-<yyyy-mm-dd>
   ```

   `rune-bump` runs every test `FORK.md` names and attn's native suite, and
   pushes the fork's `main` only when both pass. A green sync moves the fork's
   `main` and the pin without asking anyone. When attn's native suite
   fails because upstream renamed or reshaped what attn calls, adapt attn:
   commit the change, drop the pin move with
   `git checkout -- native/Cargo.toml native/Cargo.lock`, and run
   `rune-bump` again.
4. Commit the pin move and land it with `land`, as the `land-on-main` skill
   says. Land soon after `rune-bump` pushes the fork's `main`.

## Tell the user

Tell the user once per sync, with an ask that holds no question when the pin
landed:

```sh
attn ask --seed <stake> --subject "Rune synced to upstream <dev commit>" <<'ASK'
attn now pins Rune `<fork main>`: upstream's `dev` through `<dev commit>`,
<n> commits. The digest by area is [digest.txt](<path on the stake>).

- Rows dropped because upstream now covers them: <row, upstream commit>
- Clashes: <row, upstream commit, which behaviour won and why>
- Build peak of the `rune` lib tests: <GB>
ASK
```

When the sync stays red, ask instead: name the failing test, whether it fails
on upstream's `dev` alone, what you tried, and the branch. Leave the pin where
it is.

Then note on your stake: upstream's `dev` commit, the fork's `main` and attn's
landed commit, the wall time, the count of conflicted files, the rows dropped,
the clashes and the build peak. Remove the Rune worktree with
`git -C ~/projects/rune worktree remove ~/projects/rune--sync-<yyyy-mm-dd>`
and the attn worktree the same way.
