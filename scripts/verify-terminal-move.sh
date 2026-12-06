#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

env -u ATTN_CODEX_SHARED_PROFILE -u CODEX_THREAD_ID \
  ./scripts/test-go.sh --packages -v "$@" -run \
  '^(TestTerminalMove.*|TestTerminalOpenCreatesOnlyTheExplicitNumberedDesktop|TestTerminalCommandsAddressEachTileOfASharedConversation|TestUnplacedAgentsKeepTheirTerminalAcrossPlacementAndRestart|TestTerminalCLIDesktopAndProfileReach|TestACommandCarryingItsTerminalsIDSpeaksAsTheSessionTheTerminalShows|TestReopenReturnsToItsNumberedDesktopEvenAfterItWasRemoved)$' ./internal/daemon ./cmd/attnd
make check-prompts
./scripts/test-go.sh --packages -run '^TestLegacyPromptCompatibility$' ./internal/harness/builtin
if rg -n 'desktop_move_session|DesktopMoveSession|MoveSessionToDesktop' \
  internal/protocol internal/client; then
  exit 1
fi
