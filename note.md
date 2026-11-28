Three fixes to the home move's fix shell (seed s-5mvav4):

- **Tab onto the fix terminal no longer traps the keyboard.** Focus by any route, Tab included, now gives the shell the keys, as a click does. Before, the terminal swallowed every key while nothing held them.
- **Cancel or Close while a fix shell starts, then a dropped link, no longer orphans the shell.** Only a refusal or an unsent spawn forgets it. A dropped answer keeps it until the home shows the binding, and then ends it.
- **A move that starts ends every fix shell, on every machine.** Before, a CLI `attn home move B` left a fix shell held for machine A, hidden, until a check of A passed or A was removed. The shells end before the fence and the snapshot.

It also fixes the flaky stack test `TestJoinRefusesWhileTheMachineHasOpenSessionsAndLeaveBringsItsOwnHomeBack` (s-zmwzxd). The test spawned fake Claude in a world that never installed it, which failed about half the runs on main.
