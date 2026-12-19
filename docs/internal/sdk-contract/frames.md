# Frames

How the SDK at the pin (0.3.353, CLI 2.1.353) reads the frames that end a run. Each statement cites the scenario or probe that shows it.

## A run without idle ends at the ceiling

- After a `result` with no `session_state_changed` `idle` behind it, a string-prompt query that registered a `canUseTool` callback keeps stdin open until the run-end ceiling, then ends stdin. The ceiling is 600,000 ms. `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`, set for both the SDK's process and the CLI, replaces it. (probe `frames/result-without-idle`)

The probe runs the scripted CLI, which sends `session_state_changed` `running`, an `assistant` frame and a `result`, then waits for stdin to end.

| `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` | Runs | `result` to stdin end | Spread | Window |
| --- | --- | --- | --- | --- |
| unset | 1 | 600,007.3 ms | — | — |
| 1000 | 20 | 1,003.0 to 1,007.9 ms | 4.9 ms | 1,000.5 to 1,010.4 ms |
| 3000 | 3 | 3,005.1 to 3,006.1 ms | 1.0 ms | 3,004.6 to 3,006.6 ms |

Receipt: `go run ./scripts/sdk-parity timings [--env CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=<ms>] <probe>.json` on ai-sandbox (Linux), 2026-12-19. The probe and the raw samples are on seed s-7amjzt. With the variable set low on both sides, a run-end scenario shows the rule within seconds.
