# attn can now follow nightlies, and one workflow run makes one

Settings → Updates has a new row, **Get**, with **Releases** and **Nightly**. An
install that follows nightlies is offered each nightly in the app, the way
releases are offered today, and no releases. Everybody else is offered releases
only. Until you pick one, an install follows the line of its own version, so
nothing changes for anybody on a release. No nightly is public yet.

Below, a nightly is offered the next one, installs it and comes back as the new
version. This is real time, in a test Mac with a local stand-in for GitHub:

![A nightly updates itself to the next nightly](https://land-feed.caketroll.cloud/m/SolenesInc/attn/57166627eeee4da4360d9c5932b02bf5570bafaa49369a5cea5a42e0ceccc5dc.gif)

**Going back** is the same row: choose Releases, keep the nightly until the next
release comes out, and take that release. It has to be a newer version, because
an older attn cannot open a database that a newer one has upgraded.

## How a nightly is told apart

By its version only: `0.20.1-nightly.20261230`, one patch above the latest
release. That sorts after `0.20.0` and before `0.20.1`, so the next release always
counts as newer than the nightlies before it. On GitHub a nightly is a prerelease,
which GitHub never names as the latest release, and that is where installs on
releases look. Installs on nightlies read the repository's `releases.atom`.

## How it gets made in time

A GitHub Mac needs about 50 minutes to compile attn. So it no longer compiles for
a nightly. ARM Linux machines compile the Mac's programs and stop before
the last step, linking, which needs Apple's own tools. The Mac does that step,
signs, and tests the app while Apple notarizes it.

```mermaid
flowchart LR
  C[Choose the newest reviewed commit that passed CI] --> L1[Linux compiles the Mac's daemon]
  C --> L2[Linux compiles the Mac's app]
  C --> L3[Linux compiles the small programs]
  C --> L4[Linux compiles and checks the Linux programs]
  L1 --> M[Mac links, signs, tests, notarizes]
  L2 --> M
  L3 --> M
  M --> P[Publish a prerelease]
  L4 --> P
  P --> D[Delete nightlies older than 30 days]
```

The workflow, `Release nightly`, makes nothing when the newest reviewed commit is
already public. When a night fails, it publishes nothing and opens an issue. For
now it runs only when somebody starts it, and a push to `rehearsal/nightly` runs it
without publishing. What starts it every night comes later.

Normal releases also change a little: both sets of Linux programs are now compiled
on ARM machines, and each set is then checked on a machine of its own kind.
