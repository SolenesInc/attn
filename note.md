Fixes main, red since 469b4acd02. TestATierCallUsesTheSavedOverrideOnceAMissingExecutableReturns and TestAHarnessOnlyTheLoginPathHasStaysSelectableAfterAFailedCapture failed every run.

Cause: a program-mode world puts the fake ssh on PATH. It did so by re-appending the PATH that prepareWorld captured, which overrode the bare PATH these tests set with t.Setenv. The daemon then found claude again.

Fix: testworld's PutOnPath records the directory, and Stack.env prepends it to the PATH the process actually starts with.

Checks run:
- Both tests passed 5×.
- Every login_env, model_tiers and outposts wire test passed.
- 248 of 249 cmd/attnd stack tests that use the fake ssh passed. The one failure was the existing flake TestAnOutpostFollowsTheAttnStackSettingOfItsHome, which s-945cff owns and which first failed at 0d244ac9c, before 469b4acd02.
- make lint-go passed.
- An adversarial reader found nothing.
