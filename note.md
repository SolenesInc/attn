**Wire tests: `settle` now waits for mail on its way to an agent**

Production behaves as before; this changes what a test's `settle()` waits for.

When the daemon kicks a mail or doorbell delivery, the delivery runs in the background. `settle()` could return before it had typed anything, so a test looked too early. A kicked delivery now holds the test's clock until it ends. It lets go while it waits for something it cannot end itself: the Claude mod's answer, or its turn behind another delivery.

Of 24 inbox tests tried as separate programs, three runs each, 38 of 72 pass, up from 31. Most of the rest look while the test's stand-in Claude is still taking its prompt, which nothing holds the clock for yet.

`stepclock.HoldUnder` and `stepclock.LetGo` carry a hold in a context, for other background work that has the same need.

The second commit fixes a test that failed about 1 in 20 because it mistook an older session update for the one it was waiting for.
