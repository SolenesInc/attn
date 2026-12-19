# Frames

How the SDK at the pin (0.3.353, CLI 2.1.353) ends a run and reads the lines a CLI writes. Each statement cites the scenario or probe that shows it.

## A run ends at the first idle after a result

The statements come from the run-end probes ([rule probes](../sdk-parity.md#rule-probes)): stdin ends where the SDK ends the run, and a permission ask the SDK answers shows the run still open.

- After a `result`, the run ends at the next `session_state_changed` `idle`: the permission ask after that `idle` gets no answer, and stdin ends. (probe `frames/probe-enum-SDKSessionStateChangedMessage.state-idle`)
- No frame between that `result` and the `idle` keeps the run open or starts a new one: a frame of every declared stdout kind and of each undeclared kind a recording captured (`system/model_fallback`, `system/ui_invalidate`), a second `result` of each subtype, `running`, `requires_action`, and the frames the SDK consumes (`control_request`, `control_response`, `control_cancel_request`, `keep_alive`). Each time the ask before the `idle` is answered and the ask after it is not. (probes `frames/probe-wire.stdout-*`, `frames/probe-capture.stdout-system-model_fallback`, `frames/probe-capture.stdout-system-ui_invalidate`, `frames/probe-enum-SDKSessionStateChangedMessage.state-running` and `-requires_action`)
- An `idle` without `sdk_host_only` ends the run too, and the SDK yields it. (probe `frames/probe-wire.stdout-system-session_state_changed`)
- When no `running` came before the `result`, the run ends at the `result`: the ask right after it gets no answer. (probe `frames/probe-run-end-without-running`)
- A `can_use_tool` that arrives after the run ended still calls the `canUseTool` callback, and its answer never reaches the CLI. (probe `frames/probe-enum-SDKSessionStateChangedMessage.state-idle`, `callbacks.jsonl`)
- A `can_use_tool` sent before the `result` and `idle` is answered before stdin ends, even when the CLI wrote both before the answer came. (probe `hooks/probe-wire.control_request-hook_callback`)
- Under a stream prompt whose input is still open, the SDK yields every frame of a turn the CLI starts on its own after a run ended (`task_notification`, `init`, `assistant`, `result`), and ends stdin once the caller ends the input. (probe `frames/probe-run-end-self-started-turn`)
- An error `result` that the CLI exits 1 after, with no `idle`, is yielded, then the query throws an error of class `error_result`, not `process_exited_nonzero`. No stdin end comes before the exit. (probe `frames/probe-run-end-error-result-exit`)

## A run without idle ends at the ceiling

- After a `result` with no `session_state_changed` `idle` behind it, a string-prompt query that registered a `canUseTool` callback keeps stdin open until the run-end ceiling, then ends stdin. The ceiling is 600,000 ms. `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`, set for both the SDK's process and the CLI, replaces it. (probe `frames/result-without-idle`)

The probe runs the scripted CLI, which sends `session_state_changed` `running`, an `assistant` frame and a `result`, then waits for stdin to end.

| `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` | Runs | `result` to stdin end | Spread | Window |
| --- | --- | --- | --- | --- |
| unset | 1 | 600,007.3 ms | — | — |
| 1000 | 20 | 1,003.0 to 1,007.9 ms | 4.9 ms | 1,000.5 to 1,010.4 ms |
| 3000 | 3 | 3,005.1 to 3,006.1 ms | 1.0 ms | 3,004.6 to 3,006.6 ms |

Receipt: `go run ./scripts/sdk-parity timings [--env CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=<ms>] <probe>.json` on ai-sandbox (Linux), 2026-12-19. The probe and the raw samples are on seed s-7amjzt. With the variable set low on both sides, a run-end scenario shows the rule within seconds.

## Lines that are not ordinary frames

The statements come from the JSON probes ([rule probes](../sdk-parity.md#rule-probes)), which write one line with `emit_raw` inside a turn, then a `result` and an `idle`.

- The SDK skips a line that is not JSON and goes on: text, an empty or blank line, two frames on one line, a frame followed by text. (probes `frames/probe-json-not-json`, `-empty-line`, `-blank-line`, `-two-frames-on-one-line`, `-trailing-text`)
- A line holding a JSON number, string or `null` ends the query with a `TypeError`, and nothing after it is yielded; the run still ends at the `idle`. (probes `frames/probe-json-number`, `-string`, `-null`)
- It yields a JSON array or an object of any shape as parsed: `[]`, `{}`, `{"type":42}`. (probes `frames/probe-json-array`, `-object-without-type`, `-type-not-a-string`)
- It reads values as JavaScript does: the integer 9007199254740993 is yielded as 9007199254740992, `1e400` as `Infinity` and `-0` as negative zero, which the driver's JSON writes as `null` and `0`. A duplicate key keeps its last value, a lone surrogate escape stays a lone surrogate, `\u0000` stays a NUL, escaped and raw non-ASCII text yield the same string, and a carriage return before the newline is ignored. (probes `frames/probe-json-integer-above-2-53`, `-number-out-of-range`, `-negative-zero`, `-duplicate-key`, `-lone-surrogate`, `-nul-escape`, `-escaped-unicode`, `-raw-unicode`, `-carriage-return`)
- It reads invalid UTF-8 as node's `TextDecoder` does: each maximal invalid subpart becomes one U+FFFD, so a lone `ff` byte yields one, and the truncated sequence `e2 9c` yields one, not one per byte. (probes `frames/probe-json-invalid-utf8-byte`, `-truncated-utf8-sequence`)
- It reads a line of any length: a `tool_result` whose content is 16,777,216 bytes, a line just over 16 MiB, is yielded whole and the query goes on. (probe `frames/probe-json-line-over-16-mib`)
