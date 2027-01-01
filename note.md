The full release now makes its Mac app the way the nightly does: ARM Linux machines compile the programs, with `attnd` in the Cargo profile `public`, and a GitHub Mac only links, signs, notarizes and packages them.

- **What it gives**, against v0.20.0, in a [rehearsal of the whole release](https://github.com/SolenesInc/attn/actions/runs/53152761603): `attnd` 345 to 141 MB, the update 344 to 290 MB, the whole run 66 to 21 minutes, and no `__eh_frame` warning. The versions are 400 commits apart, so not all of that comes from this change.
- **Shared with the nightly:** both call the new `release-mac-programs.yml`. A [rehearsed nightly](https://github.com/SolenesInc/attn/actions/runs/53161561657) is green with it.
- **Trade-off:** the release's Mac job waits for the compile jobs, while the nightly's asks for its Mac at once and polls. Waiting needs no polling and no `actions: read`, but on a day with few free Macs, the wait for one starts about 13 minutes later.
- **A missing program fails the run:** the Mac job sets up no Rust, and `RUSTC=/usr/bin/false` stops a build that would compile one.
- **Repair:** the compiled programs are kept for two days. Until then `gh run rerun <id> --failed` works, and after that the run has to start from the beginning.

Not proven before the next release: a real publish, `release-macos-app.yml` started on its own, and repairing a release with a rerun.
