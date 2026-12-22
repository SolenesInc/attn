# Return instructions text and version together from one snapshot

## Summary
- Fixed a split-read TOCTOU in `internal/harness/internal/acp/handler.go` (`instructions()`, `reconcile()`, `sendInput()`) and `internal/harness/internal/streamjson/spawn.go` (`Spawn()`, `options()`) where instructions text was read live from `HostSessions.Instructions(...)` while `openMeta.InstructionsVersion` / `Applied.InstructionsVersion` was stamped from the earlier `s.Desired.InstructionsVersion` snapshot. If `attn bot set` committed between `syncDesired` and `Sessions().Instructions`, `session/new` (or `InjectPrompt` / `Spawn`) delivered the new text while tagging the stale version, causing the reconciler to send the same instructions a second time.
- Changed `HostSessions.Instructions(id, agentTools)` to return `(string, int)` computed from a single `instructionSnapshot` in `internal/daemon/launch_context.go` (including crew charter and Chief notebook root, with `crewPrimeForSession` treating undeclared crew collections as unbound and `hostSessions.Instructions` falling back to `instructionsVersion(id)` on priming errors to prevent restart loops).
- Added `HoldACPSessionNew()` to `internal/fakeagent` / `internal/testworld` and added deterministic tests:
  - `TestACPSessionNewAndInjectStampVersionOfDeliveredInstructions` (`internal/harness/internal/acp/reconcile_test.go`)
  - Stale-`Desired` spawn assertion in `TestStreamJSONDeclarativeInstructionVersioningWithoutBotSpecialCase` (`internal/harness/internal/streamjson/reconcile_test.go`)
  - `TestABotOnAnACPChatGetsInstructionsOnceWhenBotSetRunsDuringSessionNew` (`internal/daemon/bot_wire_test.go`, holding `session/new` open while `bot set` runs for Codex and OpenCode)

## Verification
- `./scripts/test-go.sh --packages -race ./internal/harness/internal/acp ./internal/harness/internal/chat ./internal/harness/internal/streamjson`
- `./scripts/test-go.sh --packages -race -count=20 -run TestABotOnAnACPChat ./internal/daemon` (20/20 pass)
- `./scripts/test-go.sh --packages -race -count=1 -run 'TestInstructionsVersionTracksCrewPrimingAndNotebookRoot|TestABots' ./internal/daemon`
- `make lint-go && make lint-harness`
