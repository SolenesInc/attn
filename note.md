Fake-terminal Wire tests now start their daemon as a program on the fake PTY host, unless a test is marked `inProcess`. 38 of the 171 tests moved. Each passed 5 runs in program mode, and again 3 runs after the rebase.

The other 133 are marked by class, so one grep finds each group:
- `needsSteppedClock` (73): the daemon's timers and wall-clock stamps run on real time. s-bkcg5h owns this.
- `needsBubble` (55): `settle` does not cover daemon work off the job runner. s-5rejhk owns this.
- `needsTrace` (5): not yet diagnosed.

The fake host now answers shutdown before it leaves. The Stack's reap used to dial a host that was already leaving and failed tests with "unidentified: EOF".

Reviews: the adversarial reader (Sonnet) found nothing. verify-tests (Sonnet) found that the two "didn't wait" assertions in plugin_inbox could not fail on the stepped clock. Those tests went back in process (`needsBubble`), with their wall-clock check restored.

Seed s-6keh91.
