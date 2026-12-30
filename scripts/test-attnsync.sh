#!/usr/bin/env bash
# Runs the tests of Notebook sync and of the home move with attnsync, which no daemon outside the tests uses yet. The other
# test runs have the Go engine.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

# These stand among tests of other things, and move the home or read a file that has synced. The remaining tests with an
# outpost only wait until its Notebook is in sync.
elsewhere=(
  TestAHomeMoveWrapsUpTheHomesAgentsBeforeItMoves
  TestAMoveAskedFromTheChiefsSessionReturnsForItsLetterAndAHomeKilledAfterItsWrapUpStartsTheChiefWithTheStoppedRunsWhenItComesBack
  TestAReviewAutomationWhoseLastRunRanOnTheOldHomeStartsItsNextRunFreshOnTheNewHome
  TestCancellingAMoveThatWrapsUpLiftsTheHoldAndStartsOnlyTheChiefAgain
  TestCancellingAMoveWhileTheChiefWritesItsLetterTellsTheChiefItNeedNotClose
  TestAMoveThatLeavesTwoClonesBehindHandsThemToAnAgentAsOneSeed
  TestAHomeMoveCarriesTheSecretAndEachNewHomeKeepsItWhereItKeepsSecrets
  TestAMoveTheTargetNeverKeepsLeavesNoSecretInItsKeychain
  TestADisabledPluginStaysDisabledOnTheNewHome
  TestAReverseOutpostDialsItsHomeAndRedialsAfterEitherRestarts
  TestAnAppOnAMachineThatDialsItsHomeMovesSeedFilesInAndOutOfItsOwnDiskAndOpensThemThere
  TestAnOutpostCarriesOnAfterItsBridgeIsCutAnywhere
)
in_files="$(awk '/^func Test/ { sub(/^func /, ""); sub(/\(.*/, ""); print }' \
  cmd/attnd/notebook_sync_stack_test.go cmd/attnd/notebook_sync_crash_stack_test.go cmd/attnd/home_move_stack_test.go \
  cmd/attnd/attnsync_stack_test.go cmd/attnd/attnsync_move_stack_test.go)"
names="$(printf '%s\n' "$in_files" "${elsewhere[@]}" | paste -sd '|' -)"
ATTN_HARNESS_NOTEBOOK_ENGINE=attnsync exec ./scripts/test-go.sh --packages -count=1 "$@" -run "^($names)$" ./cmd/attnd
