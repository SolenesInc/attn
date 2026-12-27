# Phone push tests no longer read daemon.log to prove a push was suppressed

Fixes the failure of `TestPhonePushBellExpiryHeldPushSnoozeQuietAndAutomationsQueue` in main run 52102275759. Tests only; the daemon is unchanged.

**Cause.** The daemon writes `daemon.log` on its own thread. The later ask's push reached the phone, and the test read the file, before that thread had written the "suppressed" line.

**Change.** The phone gets pushes in order, so a push that was not suppressed arrives before the ask each test expects next. The log checks repeated that with a race and are gone. Two tests that are about a log line now wait for it with `AwaitLogged`. The paused phone's default level is now "all", so only the pause can keep it silent.

**Checks**

| Run | Result |
|---|---|
| Base, only the log thread starved | 8 of 10 fail with CI's error |
| Fix, same starvation | 10 of 10 pass |
| Each of the 5 suppression reasons disabled in a scratch build | a test fails every time |

Review: `verify-tests` had no findings. One adversarial reader found that the paused phone had lost its only check; that is fixed.
