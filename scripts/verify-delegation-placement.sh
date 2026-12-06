#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
./scripts/build-libghostty-vt.sh
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID ./scripts/test-go.sh --packages "$@" \
  -run '^Test(Delegation.*|AnInterruptedDelegationKeepsItsOutpostAcrossAHomeRestart|ADelegationCrashedAroundItsTendFinishesWithOnePlantAndOneTend|DelegationAndTerminalOpenDefaultToTheCallersMachineAndDelegatedSeedsHoldAcrossRestarts|DelegateResolvesRelativeCwdFromALinkedWorktree|AfterACrashADelegationNeverAdoptsAWorktreeItCannotProveItCreated)$' ./cmd/attnd
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID ./scripts/test-go.sh --packages "$@" \
  -run '^Test(AWorktreeProviderCreatesOrDeclinesTheWorktreesAttnRegisters|RetryAfterAWorktreeProviderFailedPastItsCheckoutTakesTheWorktreeItMade|RetryingADelegationConvergesOnOneOperation|ADelegationReportsTheProviderWorktreeWhenItsAfterCreateHookFails|ADelegatedWorktreeStartsFromTheExactBaseWhereItWasAsked|ADelegatedCheckoutThatCannotBeHonouredIsRefusedByName|ADelegationRetryReturnsTheAcceptedOperationAfterTheRolesChange)$' ./internal/daemon
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID ./scripts/test-go.sh --packages "$@" \
  -run '^TestLegacyPromptCompatibility$' ./internal/harness/builtin
