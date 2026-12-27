A run of all tests on `main` no longer waits for the check that builds the Linux programs the way a release does. That check now runs at night, on the commit that prepares a release, and when someone starts a full run by hand.

The check is called Release Preflight. It compiles attn's three Linux programs with full optimization, for Intel and AMD machines and for ARM, and makes sure they start on old Linux versions. That takes 16 to 23 minutes. Until now it ran after every change to a build script, a dependency list or a CI file, and nothing used the programs it built there. `main` tests one commit at a time, so the next landing waited too.

| Run 52066800531 | Done after |
|---|---|
| Every test | 712 s |
| Release Preflight | 1,369 s |

```mermaid
flowchart LR
  L[A landing] --> T[Tests] --> V[Verdict on main]
  N[Nightly run, or a run started by hand] --> T2[Tests] --> V2[Verdict]
  N --> P[Release Preflight] --> V2
  R[Release commit] --> T3[Tests] --> V3[Verdict]
  R --> P3[Release Preflight] --> V3 --> G[The release takes these programs]
```

A release still gets the programs that the check built from its own commit, with the same settings as before. Pull requests keep the check as it was.

The price: a change that breaks only the ARM build, or only old Linux versions, can now stay unseen on `main` until the next night. It cannot reach a release, because the release commit runs the check. From 8 to 26 December the check found one such fault in about 617 runs.
