# A failed delegation gives the seed its earlier authorization back

When you hand an existing seed to another agent with new words on what it may do, and that agent cannot start, the seed now goes back to the words it had before.

Before, only half of the hand-over was undone. The seed returned to its earlier agent, but kept the words meant for the one that never started. Say a seed says "Ask me before landing." You hand it to a second agent with "You may land on main.", and that agent fails to start. The first agent holds the seed again, and until now it would have read that it may land.

| The seed after the failed start | Before | Now |
|---|---|---|
| who works on it | the first agent | the first agent |
| what it may do | "You may land on main." | "Ask me before landing." |
| its log | says the start failed | says the start failed |

The daemon already kept who held the seed before a delegation, so that it could undo one. It now keeps the authorization beside it. If someone changes the words after the delegation set them, those newer words stay. The log is history, so nothing is removed from it: the entries of the attempt stay, followed by the one that says it failed.
