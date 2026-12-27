After a landing, the checks and tests of the native app should finish in under 10 minutes instead of 12 to 13.

CI did everything for the native app in one row on one machine: clippy, a few small checks, then all tests. Now two machines share it.

| Job | What it does | Expected |
| --- | --- | --- |
| `Native / ubuntu-24.04 (lint)` | clippy, formatting, policy checks, the browser runtime check | about 2.5 minutes |
| `Native / ubuntu-24.04 (tests)` | compiles and runs every test, also the ones that act as Linux | about 9 minutes |

The tests also run 16 at a time instead of 4. Most of the app's wire tests wait for half their time, so the four cores stood idle. On four cores, 185 of them took 13 seconds with 4 threads and 8 seconds with 16. Some tests of modules have limits in real time, such as how long a script may run. I ran 334 tests of modules and tiles six times this way, and all passed.

No test is left out. The Mac keeps one job, because its machines are few. The next runs on `main` show the real times, and I will put them on the seed `s-sbxwnz`.
