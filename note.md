The daemon's tests on a Mac now run on three machines instead of two, so each one should end in 17 to 19 minutes. On 29 December the two took 21 to 29. Every test still runs, once.

The Macs run this list at night and for a release. Victor's limit for any full list is 20 minutes, and the tests alone took 15 to 20 of the 21 to 29. The rest is setting up and compiling the test programs, which each machine still does, so a third machine costs about six more Mac minutes per run.

| Per machine | Two machines | Three machines (computed) |
|---|---|---|
| Set up, take over last night's build | 3 min | 3 min |
| Compile the test programs | 2 to 6 min | 2 min |
| Tests | 15 to 20 min | 12 to 14 min |
| Extra Rust tests, first machine only | 1.5 min | 1.5 min |

All three now start from the build that the first machine kept the night before. Until now each took over only its own, and on 29 December the second machine had none, because GitHub had no Mac for it that night.
