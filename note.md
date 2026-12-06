**Steers and interrupts report how the turn took them, whichever delivery placed them.**

`attn agent msg --steer` to a working Claude could come back `notified` or `queued`, though the steer was held for the next tool call (or should have been). Two daemon races caused it, and they made `TestASteerReachesAWorkingModdedClaudeAtItsNextToolCallWithoutStoppingTheTurn` flaky on main:

- When another delivery (the working-state inbox kick, or another agent's message) placed the steer first, the command read only its own receipt. The result now reads the message's record: held with its turn → steered or interrupted.
- Since a06b8b813, the app is shown the monitor's saved view, which can lead the applied view the inbox read. The inbox now decides from the same committed view, so a steer to an agent shown working steers.

Paired, under `-race` and CPU load: origin/main 3/300 fail, this landing 0/300. Each race has a wire test that fails without its fix.
