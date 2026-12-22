Judges every snooze deadline in the session monitor, and the instant that attn session snooze resolves, on the daemon's clock (seed s-bkcg5h). Production keeps real time through a nil clock. Turn, run and evidence stamps stay on wall time, because they are compared with stamps harnesses and terminals report in wall time.

Two test fixes come with it.
- TestASnoozeTheDaemonCrashedWhileWakingWakesAfterTheRestart often crashed the daemon before the snooze was saved, so it checked nothing in about half its runs. It now waits until the app sees the snooze: with the lapsed wake removed from Monitor.Arm it fails 12 of 12, without that it passes 20 of 20.
- TestAQueuedInboxItemNeverReopensAClosedSession sent its mail before the recipient was working. It failed 7 of 25 on main and now passes 50 of 50.

Paired sharded internal/daemon and cmd/attnd runs, side by side, before the queued-mail fix and the rebase: 2175 run on each side, 4 failed on the change and 2 on base, median time ratio 1.02. The three that failed only on the change were repeated on both sides:
- the queued-mail test: 8 of 25 against 7 of 25 on base, fixed here
- TestAnOutpostStopsTheLanguageServerOfAReviewTheHomeShowedWhenTheHomeIsGoneAndWatchesItAgainOnReconnect: 18 of 103 against 16 of 103 on base, mostly under heavy load; not fixed here
- TestRemoteShellSurvivesBridgeLossAndDaemonRestarts: 0 of 8 on both sides
