# 49 more Wire tests run against a real daemon process

Most of attn's Wire tests start the daemon as its own program. These 49 still ran it inside the test process, because they needed something a program did not have: terminals that end with the daemon, a clock that starts in 2000, or timers that fire one after another during a long wait. Three test marks now give them that: `terminalsEndWithDaemon`, `startsIn2000` and `advancesInStepsOf`.

1,705 tests now run against a program. The other 88 each name the one thing a program still lacks, in place of "nobody knows yet":

| What the test needs | Tests |
|---|---|
| Daemon timers and time readings on the stepped clock | 24 |
| A fake or a setting that the test puts in its own process | 21 |
| The synctest bubble | 20 |
| A clock that stands still between steps | 11 |
| A connection that the test can fill | 4 |
| A stop that closes the store | 3 |
| Three smaller causes | 5 |

Two tests changed how they wait, not what they promise. The one about typing during a held phone push expected silence at exactly the 90-second limit; it now looks at 60 seconds and expects the push at 90. As a program it catches a push that goes out early, which it missed before.

Only test files change.
