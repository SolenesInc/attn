# A wait's 20-minute check no longer gets lost, and 7 more tests run as programs

The supervisor looks at an agent that waits on background work 20 min, 1 h and 4 h after its last model request. When something else about the session changed in the moment a check was due, the check was lost, and the next look came 40 min later.

| What came first | Before | Now |
|---|---|---|
| The other change | it stopped the due check's timer and armed the 1 h check | a due check keeps its timer |
| The check, and the change came while it was judged | the verdict was dropped as out of date, and nothing judged again | the check is judged again while the wait is the same |

A run passing 20 min is such a change, so the two can meet. That is how main went red in run 51015485979, in `TestABackgroundParkedWorkingAgentOpensATurnWhenUnansweredOrKeptWaiting`. It failed 1 of 890 runs here too. The code is older than the commits of that run.

The new test lets both fall due in one step of the clock. It failed 10 of 10 before. Now it passes 60 of 60, and 20 of 20 with `-race`.

The second commit starts the daemon as a program in 7 more Wire tests. What they assert is unchanged. Three of them check that something does not happen, and with the product broken on purpose each still fails, 20 of 20.

Seed: s-5rejhk
