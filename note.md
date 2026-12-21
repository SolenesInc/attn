`TestPhonePushSentLedgerSurvivesRestart` no longer stops unrelated landings.

The test restarted the daemon as soon as the phone's push went out, before the daemon had saved its place in the event log, so the push was sent again after the restart. That resend is expected behavior: the phone replaces the first notification. The test now waits until the place is saved. It also runs as a program now, where the same race used to make it fail.

Under load, main failed 28 of 500 runs, and this change none of 500. Only the test changes.
