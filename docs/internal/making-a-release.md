# Making a release

## Cut a release

Run from a clean, up-to-date `main`, **inside attn in the profile that holds
attn's seeds** (so `scripts/compile-changelog.sh` can read seed titles and notes
via `Attn-Seed:` trailers):

```sh
./scripts/release.sh vX.Y.Z
```

- If `release.sh` stops because `reviewed` is behind, run
  `.agents/skills/review-main` or wait for review automation.
- `release.sh` picks the newest commit of `main` that is in `reviewed` and has
  green `Acceptance`. It adds one commit with the changelog, the version and the
  manifest, pushes that commit as `release/vX.Y.Z`, and opens a PR.
- The release ships the head of that PR. Work that lands on `main` after the
  pick ships with the next release and needs no review for this one.
- The changelog covers the commits after the previous pick. Dated sections that
  someone wrote by hand since the last release are folded into the new one.
- To reword the changelog, push to the release branch. CI then starts again.
- Do not press **Update branch** on the PR. A release branch that holds any
  other change is refused.
- Wait until `Acceptance` and `Full macOS run` are green on the PR's head. They
  come from the push of the release branch. The PR's own run checks only the
  shape of the candidate. If automated acceptance cannot cover the commit,
  record the manual receipt printed in the release PR and rerun CI's push run.
- **Merge the PR with a merge commit.** The merge is the approval, and it brings
  the changelog and the version to `main`. `main` asks for a linear history, so
  a repository admin has to merge. A squash or a rebase leaves the checked
  commit off `main`, and the release is refused.
- After the merge, the workflow `Release merged candidate` tags the PR's head
  and starts the publication. If you merge before CI finishes, it tags when CI
  is green.
- **Hotfix:** fix forward on `main`, then release a patch version.
- Update What's New (`native/crates/attn-app/src/whats_new/`) for milestones.

## Manual dispatches and recovery

- **Signed, notarized macOS build without releasing** (signing secrets live only
  in GitHub Actions):

  ```sh
  gh workflow run release-macos-app.yml -f version=0.16.0
  ```

- **Retry a failed publish** (runs every gate on the tag again):

  ```sh
  gh api --method POST repos/SolenesInc/attn/dispatches \
    -f event_type=release -F 'client_payload[tag]=<tag>'
  ```

- **Fix a broken candidate:** land the fix on `main`, and wait until it is in
  `reviewed` with green `Acceptance`. Close the release PR if it is open, delete
  its branch, and run `release.sh` again with the same version. The new pick
  contains the fix and everything that landed before the fix. Do not
  cherry-pick the fix onto the release branch, because the release is then
  refused. If you had already merged the PR, `reviewed` must contain that merge
  first.

- **The PR conflicts with `main`:** this happens when `CHANGELOG.md` changed on
  `main` after the pick. Do not use GitHub's **Resolve conflicts**, because it
  merges `main` into the release branch. Once the checks are green, a
  repository admin resolves it in the merge commit instead. Keep the release's
  section, and put the entries that landed after the pick in a dated section
  above it:

  ```sh
  git fetch origin
  git switch --detach origin/main
  git merge --no-ff origin/release/vX.Y.Z
  git add CHANGELOG.md && git commit --no-edit
  git push --no-verify origin HEAD:main
  ```

- **The tag is refused:** GitHub can refuse to let a workflow tag a commit whose
  workflow files differ from `main`. The log of `Release merged candidate` then
  prints the two commands that create the tag and start the release. Run them
  only from that log, because it prints them after every gate has passed.

- **Lost macOS job:** a macOS job that no runner picked up needs no fix. The
  workflow `Restart lost macOS jobs` starts it again, within the limits in the
  `sheriff` skill's Gotchas. If the job is still lost after that, rerun it
  yourself.

- **Rehearse the Linux programs without releasing.** Give it a commit and a
  run whose preflight built that commit with the `public` profile. The
  programs end as workflow artifacts:

  ```sh
  gh workflow run release-preflight.yml -f attnd_profile=public
  gh workflow run release-linux.yml -f version=0.16.0 -f ref=<sha> \
    -f preflight_run=<run id> -f preflight_attempt=1
  ```

## Where the Linux programs of a release come from

- On the push of a release branch, CI's Release Preflight builds attnd and attn
  for both architectures with the Cargo profile `public` defined in
  `rust/Cargo.toml` and `cli/Cargo.toml`. It checks attnd, attn, and
  attn-pty-host, and uploads them with a `bundle.json` for seven days.
- `release-linux.yml` takes the bundle of the CI run and attempt that
  `scripts/release-tag-gate.sh` accepted, writes the release's identity into a
  copy of attnd and runs the checks again.
- `scripts/linux-bundle.sh` refuses a bundle that is missing, expired, damaged,
  or built from another commit, a changed tree or other settings. The release
  then compiles the programs with the same profile, which is much slower
  than taking a bundle. The run shows a notice, and the step's log says why.
- In the Mac app, attn uses the `public` profile, while attnd keeps `release`.
  The `public` profile of attnd takes too long to build on GitHub's `macos-15`
  runner.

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
