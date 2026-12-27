After a landing, the daemon's build in CI should go back from 15 minutes to about 6, and the app's build for the acceptance run should lose most of its 11 minutes of compiling.

CI keeps compiled Rust dependencies in a cache. The cache's key covers the lockfile and the crates, but not the file that holds the build profiles, which say how much the compiler optimizes. When a profile changed, CI took the old builds, saw that none of them fit, and compiled everything again. It then saved nothing, because the key had matched. So every run after that did the same.

| | Before the profile changed | With the stale cache |
| --- | --- | --- |
| Daemon build | 348 s (run 52046903400) | 929 s (run 52049864052) |
| App for the acceptance run, compiling the app | | 11 min (run 52049864052) |

My own change caused the first one: `5292c1a80a` made the debug daemon's dependencies faster to run, and I had not checked that CI would save them. The second came from `e2aeec26b3`, which gave source installs of the app their own profile.

The makers of the cache action, `Swatinem/rust-cache`, have fixed this, but not in a release yet. CI now uses the commit with their fix, the first one after release 2.9.3. The first run on `main` after this compiles everything once more and saves it, and the runs after that take it. The two workflows that release the phone app stay on the released version.
