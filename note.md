The tests that drive the real daemon need about a third less CPU, because the libraries inside the test daemon are now compiled with optimization.

Almost every Go test of the daemon starts its own attnd. For speed of compiling, that attnd is a debug build. Nothing in it was optimized except two libraries, so SQLite, zlib, serde and the parsing of the system's certificates ran in their slowest form in thousands of tests. Now all libraries from outside are optimized. The crates of the `rust/` workspace, where almost every edit happens, are not, so an edit there compiles as before. Three small crates of attn outside that workspace (`cli/attn` and two under `attnd-linked`) are optimized too and take 4.5 instead of 1.2 s together.

| oma, beside other builds, alternating order | before | after |
| --- | ---: | ---: |
| CPU time of 50 tests of `internal/daemon` | 30 to 39 s | 20 to 23 s |
| CPU time of 20 tests of `cmd/attnd` | 34 to 44 s | 25 to 26 s |
| An empty daemon is ready after | 102 to 160 ms | 58 to 85 ms |
| Cold build of attnd, CPU time (landing-runner, one build each) | 715 s | 1,280 s |

What the tests check stays the same: debug assertions, overflow checks and the line tables for backtraces are on in every crate as before (read from cargo's unit graph). QuickJS stays at the level its recursion depth was measured at. Releases use another profile and do not change.

The price is the cold build. Each machine pays it once, and again when `Cargo.lock` changes. CI keeps the compiled libraries in its cache, so its first run on `main` after this is slower and the next ones are not. I read those runs and put their times on the seed `s-sbxwnz`.
