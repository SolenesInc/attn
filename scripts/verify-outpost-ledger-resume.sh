#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
./scripts/build-libghostty-vt.sh
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID ./scripts/test-go.sh --packages "$@" \
  -run '^TestLedger(ReopenDuringAnOutpostsReconnectRecoveryResumesTheConversationOnItsMachineAndKeepsTheAgentRunning|RecreatesAnOutpostWorktreeAndContinuesItsConversationAndCost)$' ./cmd/attnd
env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID ./scripts/test-go.sh --packages "$@" \
  -run '^Test(ReopeningALiveOrUnknownSessionChangesNothing|AClosedSessionWhoseConversationIsGoneRefusesResume|TheReopenVerdict.*|Reopen.*|AFailedReopenKeepsItsAttemptAndRestoredWorktree|AnAppOpenedDuringResumeCanAttachWhenTheRuntimeReturns|AReopenComesBackPlacedInItsOwnProfile|EveryReopenReplaysTheSessionsLaunchContract|ADeletedProfilesSessionCannotReopen|AClosedSharedCodexSessionResumesFromTheLedgerAsPlainCodexWhileSharedCodexIsOff|AClosedPluginSessionReopensOnlyWhileItsDriverCanResumeIt|AClosedSessionOfADriverThatDoesNotResumeRefusesResume)$' ./internal/daemon
