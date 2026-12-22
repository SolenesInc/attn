# Test bot instruction change followed by home restart before next message

## Summary
- Extended `TestABotsAgentStartsWithItsInstructionsStartsAgainWithEachChangeKeepsThemThroughACompactionAndKeepsItsChatThroughAHomeRestart` (`internal/daemon/bot_stack_test.go`) to change the bot's instructions immediately before `SIGKILL` + restart and verify the next message restarts the agent on the resumed Claude session with the updated instructions.
- Extended `TestABotsInstructionsReconcileOnContinueDuringARunAndAcrossRestartAfterCompaction` (`internal/daemon/bot_wire_test.go`) to change the bot's instructions, restart the daemon (`w.restart()`), and verify the next message carries the updated instructions for both OpenCode (prompt-instructed ACP) and Codex (session-instructed ACP).

## Verification
- `./scripts/test-go.sh --packages -count=10 -race -run 'TestABotsAgentStartsWithItsInstructions|TestABotsInstructionsReconcileOnContinue' ./internal/daemon` (10/10 pass)
- `make lint-go` (exit 0)
