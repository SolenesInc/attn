Prepare home store state synchronously and publish Home desktop arrangement on Home.Resume and Outpost -> Home promotion (fixes bugs 5a6e036 and 47ee276).

Pre-landing review:
- Adversarial code reviewer: CLEAN (no P0/P1 findings; verified transMu -> activateMu lock ordering, start/stop safety, and parallel Home activation paths).
- verify-tests reviewer: addressed all findings by replacing forged/internal tests with real stack boundary checks in cmd/attnd/outpost_enrollment_stack_test.go and cmd/attnd/home_move_stack_test.go, tightening the copied surfaces_enabled predicate.

Local checks:
- make lint-go
- ./scripts/test-go.sh --packages -race -v -count=1 -run '^(TestLeavingAnOutpostRoutesSocketCommandsLocally|TestHomeMoveKeepsTerminalsAndClosedSessionsAndMovesBack|TestARolledBackHomeShowsItsWaitAndASecondRollbackEndsIt)$' ./cmd/attnd
- ./scripts/test-go.sh --packages -race -count=1 -run '^TestHeldAndYieldedHomeFenceBlocksOutpostSettingsAskAndStartupMutations$' ./internal/daemon
