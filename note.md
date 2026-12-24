# The Sheriff's red check finds a verdict however many pushes were replaced

The check that wakes the Sheriff when CI on main is red now keeps looking back until it finds a run that passed or failed. It also reads every CI track, even when one of them has no answer.

Before this, it looked only at each track's last 20 finished runs. When landings come quickly, most macOS runs are cancelled because a newer push replaced them, and others end because GitHub never gave them a Mac. Neither kind says whether main works. On the morning of 24 December all 20 were of those two kinds, so the check gave up with an error. The automation ignores the output of a check that errors, so the Sheriff did not start, although other tracks were red.

```text
before
ci-main-red: none of main's last 20 completed push ci-macos.yml runs passed or failed a job; raise run_limit
exit 1

after (current failures only)
51536261838 1    Linux push
51511943926 1    Linux full
51512450015 1    macOS push, 24 runs back
51304610970 1    macOS full
window 2026-12-24T08:00Z
exit 0
```

The check now reads 20 runs at a time and stops at the first batch with a verdict, out of the last 200 runs. In the last 998 finished macOS push runs, the longest stretch without a verdict was 77. A live check of all five tracks takes about 23 seconds, against the automation's 60 second limit.

A run that never got a Mac still does not count as green, because it tested nothing on macOS. If a track has no verdict in 200 runs, the check says so and still reports the other tracks. It ends with an error only when it found nothing red, so a red track always wakes the Sheriff.
