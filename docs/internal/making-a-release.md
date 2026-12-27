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
- Merge the release PR once `PR gate`, `macOS PR gate`, and `App acceptance` are
  green (if automated acceptance cannot cover the commit, record the manual
  receipt printed in the release PR and rerun CI).
- **Hotfix:** fix forward on `main`, then release a patch version.
- Update What's New (`native/crates/attn-app/src/whats_new/`) for milestones.

## Manual dispatches and recovery

- **Signed, notarized macOS build without releasing** (signing secrets live only
  in GitHub Actions):

  ```sh
  gh workflow run release-macos-app.yml -f version=0.16.0
  ```

- **Retry a failed publish** (refuses any tag not in `reviewed`):

  ```sh
  gh api --method POST repos/SolenesInc/attn/dispatches \
    -f event_type=release -F 'client_payload[tag]=<tag>'
  ```

- If `Acceptance` or `Full macOS run` fails on the release commit, fix on `main`
  and re-run `release.sh` with the same version. A macOS job that no runner
  picked up needs no fix: the workflow `Restart lost macOS jobs` starts it
  again, within the limits in the `sheriff` skill's Gotchas. If the job is
  still lost after that, rerun it yourself.

- **Rehearse the Linux programs without releasing.** Give it a commit and a
  run whose preflight built that commit with the `public` profile. The
  programs end as workflow artifacts:

  ```sh
  gh workflow run release-preflight.yml -f attnd_profile=public
  gh workflow run release-linux.yml -f version=0.16.0 -f ref=<sha> \
    -f preflight_run=<run id> -f preflight_attempt=1
  ```

## Where the Linux programs of a release come from

- On the commit that prepares a release, CI's Release Preflight builds attnd
  with the Cargo profile `public` (one codegen unit, full LTO, attnd's crates
  at `opt-level = "s"`), checks the three programs and uploads them with a
  `bundle.json`, for seven days.
- `release-linux.yml` takes the bundle of the CI run and attempt that
  `scripts/release-tag-gate.sh` accepted, writes the release's identity into a
  copy of attnd and runs the checks again.
- `scripts/linux-bundle.sh` refuses a bundle that is missing, expired, damaged,
  or built from another commit, a changed tree or other settings. The release
  then compiles the programs with the same profile, which took 32 minutes on
  amd64 and 37 on arm64 on 2026-12-26, against 7 seconds for a bundle. The run
  shows a notice, and the step's log says why.
- The Mac app keeps the `release` profile. On GitHub's `macos-15` runner with
  7 GB of memory the `public` attnd was still compiling after 59 minutes
  (run 52018557042).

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
