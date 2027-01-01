# Making a release

A release is one run of the workflow `Release` on a branch of its own.
`scripts/release.sh` adds a release commit with the notes and `VERSION` on top
of the commit you are releasing (its parent). The run builds that release
commit, skips any CI test suite that already passed on its parent, runs any
missing test suite once, and publishes when the required checks and builds are
green. `main` stays open the whole time.

```mermaid
flowchart LR
  A["scripts/release.sh<br/>writes the notes"] --> B["Branch release/vX.Y.Z"]
  A --> M["Notes and version<br/>land on main"]
  B --> L["Linux checks<br/>if parent not green"] --> P["Publish:<br/>tag, then public"]
  B --> T["Mac tests, where you choose<br/>skipped on CI if parent green"] --> P
  B --> S["Signed Mac app"] --> P
  B --> X["Linux programs"] --> P
```

## Cut a release

You need push access to the repository, and `git`, `gh`, `go`, `claude` and
`land`. Run the command **inside attn, in the profile that holds attn's seeds**,
because it reads the seeds that the commits name to write the notes:

```sh
./scripts/release.sh vX.Y.Z
```

For a milestone, first land What's New (`native/crates/attn-app/src/whats_new/`).

1. The command takes the newest reviewed commit of `main` and prints what it
   brings, what it leaves out, and whether that commit already has green `CI`
   and `CI macOS` runs, with links to those runs. Add `--dry-run` to see only
   that. The branch `reviewed` marks how far the review of `main` has come. To
   move it, run the `review-main` skill.
2. It writes the notes and shows them. Answer `e` to edit them, `y` to start.
   An agent, which cannot answer, passes `--yes`.
3. It starts the run, then lands the notes and the version on `main`. If that
   landing fails, the release goes on. Fix what `land` reported in the worktree
   that the command names, and run `land` there.

The notes take in what somebody wrote into `CHANGELOG.md` by hand since the last
release. An entry whose commit this release leaves out disappears from the file,
and comes back in the notes of the release that ships it.

Then follow the run with `gh run list --workflow release.yml`, which gives its
id, and `gh run watch <run id>`. With `--mac local`, a green run is not yet a
release: the version is public when the command prints `published`.

**To release another commit**, pass `--commit <ref>`, such as a commit that
already passed CI, a commit that nobody has reviewed yet, or a branch with one
fix on top of the last release. The run uses the workflows, scripts and
`Makefile` of the commit it releases, so the commit must contain the release
process that this page describes.

## Choose where the Mac tests run

| `--mac` | Where | Choose it when |
|---|---|---|
| `github` | GitHub's Macs, free | always, unless they are short |
| `blacksmith` | Blacksmith's Macs, billed by the minute | GitHub has too few Macs for the tests, and the release is worth the money |
| `local` | the Mac you run the command on, with `make mac-checks` | neither of them can run the tests, and you want to know that attn works on a Mac |
| `skip` | nowhere | you accept a release that no Mac has tested |

`Release` skips a test suite when the release commit changes only `CHANGELOG.md`,
`VERSION`, and `changelog.d` and its exact parent commit already has a green
run: a `push` run of `ci.yml` for Linux, or a `schedule` or `workflow_dispatch`
run of `ci-macos.yml` for macOS. `ci-macos.yml` checks the daemon, Rust crates,
native workspace, module checker, and PTY upgrade on macOS; the four Mac app
scenarios run in `Release nightly` on reviewed commits, so releasing a commit
that did not go through `Release nightly` (such as an unreviewed `--commit` or a
second `reviewed` push on the same day) publishes without a Mac scenario run
unless you use `--mac local`. `scripts/release.sh` prints those run links
before it asks, and `Prepare` prints them in its job summary. A GitHub API error
stops `scripts/release.sh` or `Prepare` instead of guessing. When the parent has
a green Mac run, `github` and `blacksmith` start no Mac test machine, `local`
still runs `make mac-checks` on your Mac and publishes from there, and `skip`
still skips the Mac tests.

In all four choices, GitHub builds the Linux programs and the signed Mac app,
and runs the Linux tests only when the parent commit has no green `CI` push run.
Only GitHub holds the signing keys, so every release needs one GitHub Mac to
link and sign the app. ARM Linux machines compile its programs first, because a
Mac needs 45 minutes for that.

With `local`, the tests run on your Mac while GitHub does the rest. The command
publishes with your login once both are done, so keep it running. It
needs what building attn needs, and `bash` 5, `bun`, `fish`, `neovim`, `openssl@3`
and `pnpm`. The tests of the app come first, once the notes have landed and the
app is built. For about a minute, test windows show at the edge of the screen,
take the focus and type. Until they are done, leave the keyboard and the mouse
alone and the screen unlocked, and allow the terminal under Accessibility if
macOS asks. The rest takes over an hour on an M-series MacBook Air. The command
keeps the Mac awake as long as its lid is open.

It leaves out `native-quick-capture`, one of the four app scenarios `Release
nightly` runs: that one replaces your clipboard, and it needs the shortcut that
your own attn holds.

**To stop waiting for Macs in a release that is running**, publish what it has
built. The command waits until everything but the Mac tests has passed:

```sh
./scripts/release.sh vX.Y.Z --finish --mac local   # test on this Mac first
./scripts/release.sh vX.Y.Z --finish --mac skip    # no Mac tests
```

## Repair a failed run

- **No machine picked up a Mac job.** Wait. The workflow
  `Restart lost macOS jobs` starts such jobs again for six hours when no other
  job failed. If only Mac tests are missing, you can instead finish the release
  without them, as above, or start the same branch again on Blacksmith, which
  replaces the run and keeps the notes:

  ```sh
  gh workflow run release.yml --ref release/vX.Y.Z -f mac=blacksmith
  ```
- **A job failed, and the code is fine.** Start the failed jobs again. The jobs
  that passed count:

  ```sh
  gh run rerun <run id> --failed
  ```

  The run keeps the programs compiled for the Mac for two days. After that, the
  job `macOS app` cannot get them, so start all jobs again with
  `gh run rerun <run id>`.

  A release with `--mac local` still needs your Mac to publish it: run
  `release.sh vX.Y.Z --finish --mac local`, or `--mac skip` if the Mac tests
  passed already.

- **Only `Publish` failed, because GitHub refused the run's token.** Publish with
  your own login. `<commit>` is the head of the release branch:

  ```sh
  GITHUB_REPOSITORY=SolenesInc/attn ./scripts/publish-release.sh vX.Y.Z <commit>
  ```

- **The code is wrong.** Land the fix on `main`, then run `release.sh` again with
  the same version and `--commit` with the fix, or wait until `reviewed`
  contains it. The new run replaces the old one, and the notes gain the fix.
- **The version is public already.** Release the fix as the next patch version.

## Nightlies

The automation `Review main` starts at 05:00 Stockholm, because GitHub has the
most free Macs from 05:00 to 09:00. When the review moves the branch `reviewed`,
the workflow `Release nightly` makes a nightly of the newest reviewed commit whose
CI run on `main` passed. It makes none when that commit is already in a nightly or
in the latest release, or when the day has its nightly. To make a second one that
day, or one without a new review, start it by hand:

```sh
gh workflow run release-nightly.yml
```

- **Version:** `X.Y.Z-nightly.YYYYMMDD`, one patch above the latest release, with
  the day in Stockholm. A second nightly of a day ends in `.2`.
- **What users get:** a GitHub prerelease, which GitHub never calls the latest
  release. Only installs that follow nightlies are offered it. The app finds it
  in the repository's `releases.atom`.
- **Speed:** the Mac app's programs are compiled as in a full release. The Mac job
  starts at once instead of waiting for them, and also tests the app.
- **Checks:** CI has tested the commit already, so the run tests only what CI
  does not: the app itself, on a Mac, while Apple notarizes it.
- **A failed night:** nothing is published, and the issue "No nightly came out"
  opens with the run. `Restart lost macOS jobs` starts a Mac job again that no
  machine picked up. If something else failed and the code is fine, use
  `gh run rerun <run id> --failed`. The next nightly closes the issue.
- **Old nightlies:** a run that publishes also deletes the nightlies of more than
  30 days ago, and the drafts that failed nights left.

To rehearse a change to any of this, push your commit to `rehearsal/nightly`. The
run publishes nothing and keeps the builds as artifacts. Delete the branch
afterwards.

## Rehearse without releasing

`./scripts/release.sh vX.Y.Z --rehearse` does everything on the branch
`rehearsal/vX.Y.Z`, but creates no tag or release and lands nothing. The builds
stay on the run as artifacts. Delete the branch afterwards.

To build only one part, start its workflow with a version. Both keep what they
build as artifacts:

```sh
gh workflow run release-macos-app.yml -f version=0.16.0
gh workflow run release-linux.yml -f version=0.16.0
```

## Build profiles

In releases and nightlies, `attnd` and `attn` have the Cargo profile `public` on
Linux and on the Mac. `scripts/mac-link/compile` sets it for the Mac app.

## The Chromium engine in a release

- The release app carries the CEF framework that `internal/chromium/engine.lock`
  pins, fetched from CEF's CDN at build time, and five `attn-app Helper*.app`
  helpers. Development builds carry the same ones.
- Release and development builds differ in their signing. In a release build,
  `scripts/build-app-instance.sh` signs the framework, its `Libraries/*.dylib`
  and the helpers with the Developer ID, the hardened runtime and a timestamp.
  Notarization then covers them, and attn-app and the helpers keep library
  validation on. A build signed any other way adds
  `disable-library-validation` to the app and the helpers instead, because an
  ad hoc or self-signed framework has no team for library validation to match.
- `scripts/check-macos-release-app.sh` fails a build whose engine or helpers
  are missing or signed otherwise.
- A pin bump needs no release step: the next build fetches and signs the new
  engine.

## Post-publish check (untestable in CI)

Confirm the release assets include the DMG, `attn_aarch64.app.tar.gz`,
`{attnd,attn,attn-pty-host}-linux-{amd64,arm64}`, and `SHA256SUMS-linux-*`.
Then run `brew upgrade --cask solenesinc/attn/attn`, open the app **from
Finder** (the only path that tests macOS Gatekeeper/notarization on first
launch), and confirm new agents run under the shared PTY host:

```sh
ps -o command= -p "$(ps -o ppid= -p <new agent's pid>)"  # attn-pty-host ...
```
