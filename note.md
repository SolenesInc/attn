# Scheduled tests no longer depend on the time of day

`main` was red for two reasons, and both are fixed here:

- `TestAScheduledAutomationForAMemberMessagesItWhenDue` ran its schedule twice when it started within a minute of a due time. Schedules now count from the moment they are saved, and the test helper still waited a minute for the old behaviour. It now steps to the next run the daemon names.
- `routine_wire_test.go` was not formatted.

A third test, `TestARoutinesScheduleCountsFromTheMomentItIsSet`, failed whenever it started in the last ten seconds of an hour. That is fixed too.

The 87 tests that use a schedule at real time were run with the daemon started 30 seconds and 5 seconds before the hour. These are the only ones that depended on it.
