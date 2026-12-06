#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
./scripts/build-libghostty-vt.sh
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID go test "$@" ./cmd/attnd \
  -run '^Test(Delegation.*|AnInterruptedDelegationKeepsItsOutpostAcrossAHomeRestart|ADelegationCrashedAroundItsTendFinishesWithOnePlantAndOneTend|DelegationAndTerminalOpenDefaultToTheCallersMachineAndDelegatedSeedsHoldAcrossRestarts|DelegateResolvesRelativeCwdFromALinkedWorktree|AfterACrashADelegationNeverAdoptsAWorktreeItCannotProveItCreated)$'
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID go test "$@" ./internal/daemon \
  -run '^Test(AWorktreeProviderCreatesOrDeclinesTheWorktreesAttnRegisters|RetryAfterAWorktreeProviderFailedPastItsCheckoutTakesTheWorktreeItMade|RetryingADelegationConvergesOnOneOperation|ADelegationReportsTheProviderWorktreeWhenItsAfterCreateHookFails|ADelegatedWorktreeStartsFromTheExactBaseWhereItWasAsked|ADelegatedCheckoutThatCannotBeHonouredIsRefusedByName|ADelegationRetryReturnsTheAcceptedOperationAfterTheRolesChange)$'
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID go test "$@" ./internal/harness/builtin \
  -run '^TestLegacyPromptCompatibility$'
