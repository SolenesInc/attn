# The Linux test machines build Rust through mbx

landing-runner and attn-linux now build with mbx, a cache for compiled Rust code that stands in for `cargo`. oma, ai-sandbox and the Mac use it already. When a build folder on these machines is emptied, the libraries and attn's unchanged crates come back from the cache instead of being compiled again.

Debug daemon, built on oma with 12 jobs, as the test machines build it:

| Build | Plain Cargo | mbx |
| --- | --- | --- |
| After the next landing | 156 s | 131 s |
| After the build folder was emptied | 265 s | 132 s |
| After a small edit in `attnd` | 176 s | 152 s |

About two minutes of each build go to the one crate `attnd`, which mbx cannot shorten.

```mermaid
flowchart LR
  P["real-app:linux provision"] --> M["mbx, with a pinned checksum"]
  P --> S["its settings: 60 GiB at most"]
  R["real-app:linux run, build, test, soak"] --> C["mbx's cargo, first in the PATH"]
  C --> K["cache on the machine"]
  C --> G["rustup's cargo"]
```

The machines run our own version of mbx 2.6.0. The official one can hand a build another worktree's files or old code; ours has a fix for both. `MBX_DISABLE=1` gives a build with plain Cargo. ARM guests keep plain Cargo.
