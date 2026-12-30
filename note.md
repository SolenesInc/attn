Releasing attn no longer stops anyone from pushing to `main`, and the released commit goes through the checks once. One command does it:

```sh
./scripts/release.sh vX.Y.Z
```

It takes the newest commit that review has passed (or the one you name with `--commit`), writes the notes, and starts one run on a branch of its own, `release/vX.Y.Z`. That run tests the commit, builds the programs and the signed Mac app, and publishes when all of it is green. The notes and the version number land on `main` by themselves, and nothing waits for them.

```mermaid
flowchart LR
  A["release.sh<br/>picks a commit, writes the notes"] --> B["Branch release/vX.Y.Z"]
  A --> M["Notes and version<br/>land on main"]
  B --> L["Linux tests"] --> P["Publish"]
  B --> T["Mac tests, where you choose"] --> P
  B --> S["Signed Mac app"] --> P
  B --> X["Linux programs"] --> P
```

**Why.** Before, the notes and version landed on `main` first, `main`'s own checks then had to pass on that exact commit, and only then did a second workflow build and publish it. So the release waited twice, and every push in between could turn the commit it waited for red. A branch holds the commit still without holding `main`.

**You choose where the Mac tests run**, because GitHub's free Macs are sometimes short:

| `--mac` | The Mac tests run |
|---|---|
| `github` (the default) | on GitHub, free |
| `blacksmith` | on Blacksmith, paid by the minute |
| `local` | on the Mac you type the command on, which then publishes |
| `skip` | nowhere |

A release that already waits for a Mac need not start over: `--finish --mac local` or `--finish --mac skip` publishes what it has built, once everything but the Mac tests has passed. The signed app always comes from one of GitHub's Macs, because only GitHub holds the signing keys.

**What it replaces.** This takes the place of the release flow that landed on 29 December (`5149a15384`), by the maintainer's decision. Two parts of that work stay: the lighter link step that lets the arm64 Linux build fit in GitHub's memory, and the repaired v0.18.0 changelog.

**Notes written by hand** in `CHANGELOG.md` now belong to the commit that added them. A release of an older commit no longer announces work it does not hold. If a release fails and you release the same version again with a fix, its notes are written whole again, not just for the fix.

**The trade-offs.** `skip` ships an app that no Mac has tested, and says so by its name. `local` needs your Mac for a bit over an hour, and for about the first minute its test windows take the keyboard. It leaves out the Quick Capture test, which would replace your clipboard.

`./scripts/release.sh vX.Y.Z --rehearse` runs all of it and publishes nothing. A rehearsal with `--mac skip` passed whole in 66 minutes. The guide is `docs/internal/making-a-release.md`.
