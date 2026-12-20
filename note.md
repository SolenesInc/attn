Moves the four outpost install tests to program mode (s-87nsd3, plot s-16pv4z, decision D10). Each test's outpost is now produced through the fake ssh instead of an in-process hook:

- The unpaired install builds a home from a source checkout whose outpost make target fails.
- The update test holds its probe by pausing the machine's ssh.
- Stage-fleet platforms come from each machine's uname.
- A FIFO holds the staging run, and the test opens it to see that staging has begun.

The in-process outpost factory hook is removed. TestStageFleetProbesOutpostWhosePlatformIsUnrecorded stays in process (s-brre0b).

Checks run:
- The five install tests passed 5×5 and once under -race.
- make lint-go passed.
- go vet ./internal/daemon passed on the rebased commit.
- verify-tests found nothing.
- The adversarial reader's P1 (the unpaired test needed a real cargo) is fixed with a stub cargo put first on the daemon's PATH, via the new testworld World.PutOnPath.
