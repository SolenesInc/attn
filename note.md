Each CI job that runs Go tests should start its tests about 45 seconds sooner.

The Go tests link a small Rust library, `rust/attnd-linked`, which speaks the encrypted connection between machines and judges approvals. Every job compiled it again before its first test. In run 52046903400 that took 45 seconds, and all four Daemon jobs did it after they had already waited for the daemon's build.

The library now comes from GitHub's cache. The cache key is the one that attn's build store already uses. It covers the sources, the toolchain and the platform, so a job never links a library of other sources. When there is none, the job compiles it as before and saves it for the next.

| Jobs that take it | |
| --- | --- |
| After a landing | Daemon (1) to (4), Rust daemon / Drivers, PTY upgrade, App acceptance build |
| On the Mac | Daemons (1) and (2), the module script check |

The tests do not change. The first run on `main` fills the cache. The times of the runs after it go on the seed `s-sbxwnz`.
