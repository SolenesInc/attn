# A landing builds the Rust again when main moved during its gate

**You need `land` 0.16.0 to land here now.** An older one stops at once with `land.toml: Expected no excess property at ["recheck"]` and pushes nothing. Update it with:

```sh
MISE_FETCH_REMOTE_VERSIONS_CACHE=0 mise install github:SolenesInc/land
```

or, without mise, with the `curl` line that `scripts/land.sh` prints.

Two landings on 2026-12-24 were each right alone, and together left the Rust on `main` unable to build from 08:21 to 08:37 UTC. `land` runs the gate, and when `main` moved meanwhile it rebased and pushed without another look.

Now `land` runs `scripts/land-recheck.sh` in that gap, on the rebased commits:

```mermaid
flowchart TD
  gate[gate passes] --> moved{main moved?}
  moved -- no --> push[push]
  moved -- yes --> rust{landing or arrived commits touch the Rust workspace?}
  rust -- no --> push
  rust -- yes --> check[make check-rust]
  check -- passes --> push
  check -- fails --> stop[stop, nothing pushed]
```

This is a dry run against a local copy of the repository. A landing without Rust meets a commit whose Rust does not compile:

```text
land: main moved after the gate ran on b8e423b549; running recheck instead
error[E0308]: mismatched types
  --> attn-asks/src/lib.rs:13:5
land: recheck scripts/land-recheck.sh   failed with status 2; nothing was pushed
land: this is the merged result, not your change alone: main moved from 053bd7cf92 to 3d8aeb24f2 since the checks passed.
```

What it costs, each timed once on oma, an idle 24-core machine:

| Case | Added to the landing |
| --- | --- |
| `main` did not move | nothing, it does not run |
| `main` moved, no Rust on either side | under 1 s |
| Rust arrived, workspace already built | 2 s |
| Rust, in a worktree that never built it | about 40 s |

A change to a crate that many others use costs more than the 2 s case, which touched one small crate. The whole `make check-rust` took 31 s on a warm ai-sandbox.

"Touches the Rust workspace" means the paths of the group `rust` in `scripts/landing-tests`, the same list the gate uses.
