Installing attn's app from source, or updating it from source, now compiles only what changed.

Before, any edit made the compiler build the whole app again. The app is one large crate, and the compiler cut it into at most 256 pieces whose borders moved with every edit, so it could reuse almost nothing. A new Cargo profile called `source` cuts the app into 4,096 small pieces that stay put, keeps the work of the last build, and leaves out link-time optimization, which would join the pieces again.

On the user's MacBook Air, 4 jobs at low priority, dependencies already compiled:

| The app's build after | before | now |
| --- | ---: | ---: |
| one edit, 3 runs each | 142 to 144 s | 20 to 22 s |
| 54 commits that touch the app, as an Update has | not timed again; 190 and 208 s for a similar jump on 26 December | 23 to 25 s, 6 runs |

```mermaid
flowchart LR
  M[make install, Update,<br/>named instances] --> S[profile source:<br/>recompiles the changed pieces]
  C[make build-app CHANNEL=release,<br/>the public release] --> R[profile release:<br/>as before]
```

**What it costs.** The app now takes 1.5 to 2 % more instructions while terminals paint: 288 to 292 million instructions a second with one shell printing, against 284 to 285 before. CPU time and frame times stayed in the same range. The first try cost 12 %, because the libraries under the app were cut into pieces too and lost the compiler's inlining between them. Now each library is compiled in one piece. The installed app is also smaller, 114 MB against 126 MB.

Named instances get the same build. They had a profile of their own, `fast`, that left the app unoptimized. It took 25 to 26 s for the same edit, so it is gone, together with the variable `ATTN_APP_CARGO_PROFILE` that chose between them.

Public releases keep their profile and are compiled exactly as before.

The first build after this landing compiles every dependency once more, because their settings changed.
