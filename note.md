An agent that repeats an `attn delegate` request after a restart now hears that the delegation failed only once the seed says why.

Before, there was a short gap. The daemon marks a delegation as failed first, and then a job writes the reason on the seed. A status call already waited for that job. A request sent again with the same id did not, so its caller could open the seed and find nothing there.

The gap also made `TestADelegationCrashedAroundItsTendFinishesWithOnePlantAndOneTend` fail now and then on `main`: 5 times in 90 runs before this change, 0 times in 120 runs after it. A new test holds the daemon inside the gap and checks that the answer waits.
