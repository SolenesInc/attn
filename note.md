A public release no longer compiles its Linux programs a second time, and the Linux daemon it carries is about 30 % smaller.

Before a release, CI builds the Linux programs of the release commit and checks them. The release then threw them away and compiled the same commit again, for about 18 minutes. Now it takes the ones CI built.

```mermaid
flowchart LR
  C["Commit that prepares a release"] --> P["CI builds and checks the Linux programs"]
  P --> B["Bundle: programs, checksums, commit, settings"]
  B --> Q{"Is it the bundle of the accepted CI run, whole and from this commit?"}
  G["Release gate names the accepted run"] --> Q
  Q -- yes --> S["Write the version into the daemon, check again"]
  Q -- no --> K["Compile as before"] --> S
  S --> R["Release"]
```

A bundle that is missing, expired, damaged, from another commit, from a changed checkout or built with other settings is never used. The release compiles instead, and the log says why.

The release's Linux daemon is now built as one piece and optimized across all its parts. That compile takes about twice as long, so only a release commit's CI run does it.

| Linux, amd64 | Before | Now |
|---|---|---|
| Linux build step of a release with its bundle | about 18 min | 6 s |
| The same without a bundle | about 18 min | 33 min |
| Daemon | 167 MB | 118 MB |
| Daemon, compressed | 51.9 MB | 37.5 MB |
| Resident memory after light use | 124 MiB | 95 MiB |

Idle CPU and latency came out the same within the spread. Memory is the median of three samples of each daemon in turn on one machine.

The Mac app keeps its settings. GitHub's Mac runner has 7 GB of memory and had not finished such a build after an hour. Builds on your own machine do not change.

No real release has gone this way yet. A rehearsal that published nothing took a bundle on both architectures, and a second one refused a bundle with other settings and compiled. The next release is the first to join the release gate to the bundle.
