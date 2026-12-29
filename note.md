Every date that attn writes with a day and the name of a month now has the month first. This landing changes the last places: automations, routines that run once, the crew's letters and the cleanup notice.

| Where | Before | Now |
| --- | --- | --- |
| A routine or an automation that runs once | Once on Sat 19 Dec 2026 at 09:00 | Once on Sat, Dec 19, 2026 at 09:00 |
| The next runs in the form of an automation | Tue 17 Nov at 09:00 | Tue, Nov 17 at 09:00 |
| A crew letter in Conversations | 13 Nov 2026 | Nov 13, 2026 |
| The notice before old worktrees go | 17 November | November 17 |

Agents read the same form. A routine's run is told when it was due, and an agent that sets a time in the past reads the date in the refusal, both with the month first.

A stored schedule does not change, because attn keeps times as numbers and writes the words only when it shows them.

Four tests of the daemon in Go name such a date. They stay in Go, with only the date changed. The test of the first cleanup now also checks the day in the notice and in the reason.
