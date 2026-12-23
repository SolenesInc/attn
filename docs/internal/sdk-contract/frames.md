# Frames

How the SDK at the pin yields frames, ends a run and reads the lines a CLI writes. Each statement cites the scenario or probe that shows it.

## The SDK yields every frame except its own

- The SDK yields each frame on stdout unchanged and in order, except `control_request`, `control_response`, `control_cancel_request`, `keep_alive`, `transcript_mirror` and `system/session_state_changed` frames that carry `sdk_host_only: true`. `TestEveryRecordingYieldsItsStdout` checks this on every recording. (`turns/streamed-prompt-uuids`, `turns/startup-string-prompt`, `frames/keep-alive`, `frames/transcript-mirror`)
- The CLI writes every `session_state_changed` with `sdk_host_only: true`: `running` when a turn starts, `requires_action` while a `can_use_tool` ask is open and `idle` when the CLI has nothing left to do. (`turns/streamed-prompt-uuids`, `turns/priority-next-during-tool`)
- A `keep_alive` frame in the middle of a turn changes nothing the SDK does: the turn ends at its result and `idle` as before. The scripted CLI writes it. (`frames/keep-alive`)
- With no `sessionStore`, the SDK drops a `transcript_mirror` frame. The scripted CLI writes it with only its `type`, because `sdk.d.ts` names the frame only in the doc of `SessionStoreFlush`. (`frames/transcript-mirror`)

## A run ends at the first idle after a result

The statements come from the run-end probes ([rule probes](../sdk-parity.md#rule-probes)): stdin ends where the SDK ends the run, and a permission ask the SDK answers shows the run still open.

- After a `result`, the run ends at the next `session_state_changed` `idle`: the permission ask after that `idle` gets no answer, and stdin ends. (probe `frames/probe-enum-SDKSessionStateChangedMessage.state-idle`)
- No frame between that `result` and the `idle` keeps the run open or starts a new one: a frame of every declared stdout kind and of each undeclared kind a recording captured (`system/model_fallback`, `system/ui_invalidate`, `system/session_title_changed`, `command_lifecycle`), a second `result` of each subtype, `running`, `requires_action`, and the frames the SDK consumes (`control_request`, `control_response`, `control_cancel_request`, `keep_alive`, `transcript_mirror`). Each time the ask before the `idle` is answered and the ask after it is not. (probes `frames/probe-wire.stdout-*`, `frames/probe-capture.stdout-*`, `frames/probe-enum-SDKSessionStateChangedMessage.state-running` and `-requires_action`)
- An `idle` without `sdk_host_only` ends the run too, and the SDK yields it. (probe `frames/probe-wire.stdout-system-session_state_changed`)
- When no `running` came before the `result`, the run ends at the `result`: the ask right after it gets no answer. (probe `frames/probe-run-end-without-running`)
- A `can_use_tool` that arrives after the run ended still calls the `canUseTool` callback, and its answer never reaches the CLI. (probe `frames/probe-enum-SDKSessionStateChangedMessage.state-idle`, `callbacks.jsonl`)
- A `can_use_tool` sent before the `result` and `idle` is answered before stdin ends, even when the CLI wrote both before the answer came. (probe `hooks/probe-wire.control_request-hook_callback`)
- Under a stream prompt whose input is still open, the SDK yields every frame of a turn the CLI starts on its own after a run ended (`task_notification`, `init`, `assistant`, `result`), and ends stdin once the caller ends the input. (probe `frames/probe-run-end-self-started-turn`)
- An error `result` that the CLI exits 1 after, with no `idle`, is yielded, then the query throws an error of class `error_result`, not `process_exited_nonzero`. No stdin end comes before the exit. (probe `frames/probe-run-end-error-result-exit`)
- With a `canUseTool` callback registered, the SDK keeps stdin open after a result until `idle` comes, even when the input stream has already ended. Two results before one `idle` end one run. (`turns/priority-later-during-tool`, `turns/priority-now-during-tool`)
- So does each other callback the CLI can ask. With only `hooks`, only an in-process (`sdk`) MCP server, only `onElicitation` or only `onUserDialog`, a string-prompt query keeps stdin open after a result until `idle`, and answers the `hook_callback`, `mcp_message`, `elicitation` or `request_user_dialog` the CLI asks between them. (`frames/run-end-waits-with-hooks`, `frames/run-end-waits-with-sdk-mcp-server`, `frames/run-end-waits-with-on-elicitation`, `frames/run-end-waits-with-on-user-dialog`)
- With no callback registered, the SDK does not wait for `idle`. When the input stream ends after a result, the SDK ends stdin at once, even while a background subagent keeps the CLI from going idle. The CLI then finishes the subagent and the turn the subagent's end starts, writes `idle` and exits 0, and the SDK yields all of it. (`turns/priority-later-during-subagent`)

## A run without idle ends at the ceiling

- After a `result` with no `session_state_changed` `idle` behind it, a string-prompt query that registered a `canUseTool` callback keeps stdin open until the run-end ceiling, then ends stdin. The ceiling is 600,000 ms. `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`, set for both the SDK's process and the CLI, replaces it. (`frames/result-without-idle`)
- `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0` sets no ceiling: a permission ask 605,000 ms after the result is still answered, and stdin ends at the `idle` after it. (`frames/ceiling-zero`)
- A `requires_action`, a main-thread `assistant` or a main-thread `stream_event` after the result clears the ceiling: under a 1,000 ms ceiling, a permission ask 1,500 ms later is answered. A subagent's `assistant`, with `parent_tool_use_id` set, does not clear it, and stdin ends at the ceiling. (`frames/ceiling-cleared-by-requires-action`, `frames/ceiling-cleared-by-assistant`, `frames/ceiling-cleared-by-stream-event`, `frames/ceiling-kept-by-subagent-assistant`)
- A later `result` or `running` starts the ceiling again, both once a frame cleared it and while it still runs, and stdin ends one ceiling after that frame. Under a 1,000 ms ceiling cleared by `requires_action`, stdin ends 1,000 ms after a `result` or `running` 1,500 ms later. Under a 2,000 ms ceiling, a `result` or `running` 1,000 ms after the first result moves stdin's end to 2,000 ms after it, so a permission ask 2,500 ms after the first result is answered. A permission ask answered in between neither clears nor restarts it. (`frames/ceiling-restarted-by-result`, `frames/ceiling-restarted-by-running`, `frames/ceiling-restarted-by-second-result`, `frames/ceiling-restarted-by-second-running`)
- The CLI counts the same ceiling itself from the end of stdin, and then stops the background work still running. Since 2.1.354 a pending `ScheduleWakeup` lifts the CLI's default ceiling (changelog 0.3.354#4), but not one the variable sets. The SDK's own rules do not change: stdin ends at the first result (`frames/wakeup-pending-past-ceiling`), or with a `Stop` hook registered 600,000 ms after it (`frames/wakeup-pending-past-ceiling-with-hook`), and the SDK yields what the CLI writes afterwards. Receipt for the CLI's side: single runs on CLI 2.1.356 and 2.1.353, ai-sandbox, 2026-12-23, timelines on seed s-fqf2ps.

`frames/result-without-idle` runs the scripted CLI, which sends `session_state_changed` `running`, an `assistant` frame and a `result`, then waits for stdin to end. It is tagged `slow`, because each run waits out the full ceiling, as are `frames/ceiling-zero`, whose ask comes after it, and the two `frames/wakeup-pending-past-ceiling` scenarios. Those two script the CLI because the pinned CLI's answer to `ScheduleWakeup` holds the time of day, which no two recordings share. The other ceiling scenarios set the variable through `parentEnv`, to 1,000, or to 2,000 for the two whose ceiling restarts while it runs, and space their frames with the scripted CLI's `sleep`, at least 500 ms from the ceiling.

| `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` | Runs | `result` to stdin end | Spread | Window |
| --- | --- | --- | --- | --- |
| unset | 1 | 600,007.3 ms | — | — |
| 1000 | 20 | 1,003.0 to 1,007.9 ms | 4.9 ms | 1,000.5 to 1,010.4 ms |
| 3000 | 3 | 3,005.1 to 3,006.1 ms | 1.0 ms | 3,004.6 to 3,006.6 ms |

Receipt: `go run ./scripts/sdk-parity timings [--env CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=<ms>] frames/result-without-idle` on ai-sandbox (Linux), 2026-12-19. The raw samples are on seed s-7amjzt. With the variable set low on both sides through `--env`, the scenario shows the rule within seconds.

## The CLI starts a turn by itself after background work

- A background Bash command lets the CLI go idle: the turn that started it ends with its result and `idle`. When the command ends, the CLI writes `system/task_updated` (`status: "completed"`), `system/task_notification` and `system/background_tasks_changed`, then `running`, a `system/init` without `user_message_uuids`, the model's answer, a result whose `origin` is `{"kind": "task-notification", …}` and a second `idle`. (`frames/self-started-turn`)
- While a background subagent works, the CLI writes no `idle` after the turn's result. When the subagent's ask opens after that result, the CLI writes `requires_action` and the `can_use_tool` request, then `running` once it is answered. When the subagent ends, the CLI starts a turn by itself, and the only `idle` follows that turn's result. (`frames/requires-action-after-result`)
- A background subagent that stopped while its own background command ran is woken when the command ends. While it works again, the CLI holds the result of the turn it runs meanwhile, and starts another turn when the subagent reports, so the caller is yielded the subagent's answer (changelog 0.3.354#3). With no callback registered, stdin ended at the first result, before all of this. (`frames/result-waits-for-woken-subagent`)

`frames/self-started-turn` backgrounds `sleep 2`. Its first turn ends 21 ms after `task_started` in the recording, so the command always ends after that turn.

## An error result can end a process with no idle

- When `resume` names a session that does not exist, the SDK adds `--resume=<id>` to argv. The CLI answers no `initialize` and writes no `system/init`. It writes only `result/error_during_execution` with `num_turns` 0 and the missing session in `errors`, then exits 1 without `idle`. The SDK yields the result, ends stdin, and the query throws an `Error` with `errorClass: "error_result"` and `startupFailureReason: "resume_target_not_found"`. (`frames/error-result-without-idle`)

## A caller that stops reading loses nothing

- Under `startup()`, a caller that stops reading the message stream still has its `canUseTool` callback called and answered. When the caller reads again, it is yielded every frame the CLI wrote meanwhile, including all three `system/hook_progress` frames of one command hook, each with the hook's output so far. (`frames/pause-under-startup`)
- The CLI writes a running command hook's `hook_progress` about once a second while its output grows, between `hook_started` and `hook_response`, when `includeHookEvents` is on. (`frames/pause-under-startup`)

## Lines that are not ordinary frames

The statements come from the JSON probes ([rule probes](../sdk-parity.md#rule-probes)), which write one line with `emit_raw` inside a turn, then a `result` and an `idle`.

- The SDK skips a line that is not JSON and goes on: text, an empty or blank line, two frames on one line, a frame followed by text. (probes `frames/probe-json-not-json`, `-empty-line`, `-blank-line`, `-two-frames-on-one-line`, `-trailing-text`)
- A line holding a JSON number, string, boolean or `null` fails the query with a `TypeError`, and nothing after it is yielded ([lifecycle](lifecycle.md) says how the SDK then stops the CLI). (probes `frames/probe-json-number`, `-string`, `-boolean`, `-null`)
- It yields a JSON array or an object of any shape as parsed: `[]`, `{}`, `{"type":42}`. (probes `frames/probe-json-array`, `-object-without-type`, `-type-not-a-string`)
- It reads values as JavaScript does: the integer 9007199254740993 is yielded as 9007199254740992, `1e400` as `Infinity` and `-0` as negative zero, which the driver's JSON writes as `null` and `0`. A duplicate key keeps its last value, a lone surrogate escape stays a lone surrogate, `\u0000` stays a NUL, escaped and raw non-ASCII text yield the same string, and a carriage return before the newline is ignored. (probes `frames/probe-json-integer-above-2-53`, `-number-out-of-range`, `-negative-zero`, `-duplicate-key`, `-lone-surrogate`, `-nul-escape`, `-escaped-unicode`, `-raw-unicode`, `-carriage-return`)
- It reads invalid UTF-8 as node's `TextDecoder` does: each maximal invalid subpart becomes one U+FFFD, so a lone `ff` byte yields one, and the truncated sequence `e2 9c` yields one, not one per byte. (probes `frames/probe-json-invalid-utf8-byte`, `-truncated-utf8-sequence`)
- It reads a line of any length: a `tool_result` whose content is 16,777,216 bytes, a line just over 16 MiB, is yielded whole and the query goes on. (probe `frames/probe-json-line-over-16-mib`)
