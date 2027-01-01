Tests that kill attn on an outpost no longer fail now and then with `already-running`. Nothing changes in attn itself.

When the link to an outpost ends, its home dials again at once. If no attn runs on the outpost, that new link starts one, which is what a person wants after a crash. The tests of session messages killed the outpost's attn while this way was open and then started their own. The one that the home had started could hold the lock at that moment, so the test's own attn refused to start. This is what turned `main` red in CI run 53164052605.

The tests now close the way to the outpost before they kill its attn, and open it again once the next one runs. The tests that stop an outpost in an orderly way already did so, and both now share those steps.
