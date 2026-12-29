# Two tests wait for the right thing

A test of a bot's messages failed once on main, in CI run 52444237989. The fault was in the test: it started the bot's next turn before the stand-in agent had written the last words of its earlier work.

**Cause, reproduced.** With the words held back until the next turn waits at its gate, the test gives the same text as CI: `my work endedafter the gate`.

**Repair.** The stand-in reports `ACPOwnWorkEnded` after its last words, and the test waits for that report. No timeout, no retry, and no product code changed.

**Proof.** The test passes 10 of 10, and 5 of 5 with the words 400 ms late.

## The video tile's test

The first landing of this stopped on `TestAVideoTileComesBackOnTheRecordingItWasOpenedOnAndTheMachineThatHoldsIt`, which also failed on main at 0a2fa1c46. It failed 1 of 10 on this branch and 0 of 20 on main, and the change above does not touch what it runs.

**Cause, reproduced.** After a restart the outpost can connect before the test's app does. The app then has it in its first state, and no `outposts_updated` follows. With the app two seconds late, the old test failed and the repaired one passes.

**Repair.** The test looks at the first state before it waits. It passes 20 of 20.
