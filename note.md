# Keep a later turn's verdict when an earlier turn's comes late

An agent stops, and a model judges what its reply asks of you. When the agent stopped again before that verdict came, the old verdict replaced the new one: an agent that asked you a question showed as idle. The old verdict also ended the wait of auto-settle, and let a repeated stop pay for a second model call on the same turn.

| | Before | Now |
|---|---|---|
| First turn's verdict (`idle`) comes after the second turn's (`waiting_input`) | the agent shows `idle` | the agent keeps `waiting_input` |
| First verdict comes while the second classifier runs | auto-settle no longer waits for the second one | it waits |

`TestASlowVerdictOnAnEarlierTurnLeavesTheLaterTurnsVerdictStanding` holds the first verdict at a pause point. Without the fix it fails with "the agent shows idle ... want it still waiting on the user". With the fix it passes, with its neighbours in `quiet_notifications_wire_test.go` and all of `internal/sessionmonitor`. A separate reader compared the sequences and found no defect.

The Rust daemon gets the same change on its own branch.
