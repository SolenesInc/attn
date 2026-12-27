CI's daemon tests, the last to finish in a run, now run on eight machines instead of five.

The same tests run, in 24 parts instead of 12. In the last run the parts took 161 to 270 seconds each. Halving them should bring the longest Daemon job from about 7 minutes to about 5. A run then uses about 15 of the 20 jobs that GitHub gives us at once.

The second change corrects one of mine from an hour ago. The daemon build restores what the compiler remembered of an earlier build. That helps only while no crate's `Cargo.toml` changed in between:

| Four cores of landing-runner, one full run to the next | seconds |
|---|---|
| no stored state | 175 |
| stored state, manifests unchanged | 123 |
| stored state, a manifest changed | 208 |

The stored state is now found by the manifests, so an unusable one is never fetched.
