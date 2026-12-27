# GitHub builds a release's Linux programs only when that can tell us something

After nearly every landing that changed the daemon, GitHub built it once more the way a release does, for Intel and for ARM. That took about 38 minutes of machine time per landing. It was also the longest job in six of the last eight finished Linux runs, so it decided how long a run on `main` takes.

In about 617 runs since 8 December it found one real fault. That landing had changed `Cargo.lock` and a build script.

```mermaid
flowchart LR
  L["A landing"] --> Q{"Does it change how<br/>a release is built?"}
  Q -- "Cargo files, toolchain,<br/>build scripts, CI itself" --> B["Build both release programs"]
  Q -- "no" --> S["Skip"]
  N["Every night"] --> B
  R["Every release commit"] --> B
```

Replayed on the 1,806 commits since 20 December, 176 would build them instead of 1,491, and the one with the fault is among the 176.

**What we give up:** code that breaks only on ARM or on an old Linux system now shows the next night or on the release commit, not within half an hour. No release can go out without this build, because a release commit always runs it.
