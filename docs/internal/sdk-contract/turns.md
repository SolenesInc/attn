# Turns

How the SDK at the pin sends prompts and yields the frames of a turn. Each statement cites the scenario that shows it. A scenario runs the real CLI against the fake API unless it says it runs the scripted CLI.

## Prompts on stdin

- The SDK writes the `initialize` control request first. Under `query()` it writes the first user message right after it, without waiting for the answer. (`turns/text-reply`, `turns/streamed-prompt-uuids`)
- Under `startup()` the SDK sets `CLAUDE_CODE_SDK_READS_STARTUP_MARKS=1` and writes the first user message only after the `initialize` answer. Before that answer the CLI writes `keep_alive` frames that carry a `startup_mark`, 31 of them on this CLI. The SDK yields none of them. (`turns/startup-string-prompt`, `turns/startup-streamed-prompt`)
- A string prompt goes out as `{"type":"user","session_id":"","message":{"role":"user","content":[{"type":"text","text":"…"}]},"parent_tool_use_id":null}`, with no `uuid`. (`turns/text-reply`, `turns/startup-string-prompt`)
- A message from a prompt stream goes out as the caller built it. `uuid`, `priority` and `shouldQuery` pass through as given, and the SDK adds no `session_id`. (`turns/streamed-prompt-uuids`, `turns/priority-later-while-idle`, `turns/should-query-false`)
- `verbatimPrompts: true` adds `"client_composed": true` to each streamed message. (`turns/verbatim-prompts`)
- `Query.streamInput` writes each message of its iterable and resolves to nothing. When its iterable ends, the SDK ends stdin, even though the query's own prompt stream is still open. The turn already sent still runs to its result. (`turns/stream-input-call`)
- While a `canUseTool` ask is open, the end of `streamInput`'s iterable does not end stdin. The streamed message goes out at once, the ask's answer after it, and stdin ends only after the turn's `result`, under a string prompt and a stream alike. The scripted CLI asks. (`turns/stream-input-ends-during-ask`)
- When `streamInput`'s iterable throws, the call rejects with that error. Stdin stays open and the query goes on: a message sent after it runs its own turn. The scripted CLI answers. (`turns/stream-input-throws`)
- A `control_request` item in a prompt stream ends the query with a `TypeError`, with or without `canUseTool`. The SDK writes nothing for the item, yields nothing more, not even a `result` the CLI already wrote, and stops the CLI as `close()` does (`turns/control-item-in-prompt-stream-stubborn-cli`). The same item given to `streamInput` rejects that call with a `TypeError`; nothing is written, and the query goes on to its result, though changelog 0.3.346#9 says the `TypeError` ends a `query()`. The scripted CLI answers. (`turns/control-item-in-prompt-stream`, `turns/control-item-in-prompt-stream-with-can-use-tool`, `turns/control-item-in-stream-input`)
- An `update_environment_variables` item is skipped, in a prompt stream and in `streamInput`: nothing is written, the query goes on, and `streamInput` resolves. (`turns/update-environment-variables-item`)
- An `assistant` or `system/compact_boundary` item in a prompt stream is written to stdin unchanged (changelog 0.3.345#10). (`turns/assistant-items-in-prompt-stream`)

## The frames of a turn

- Every turn opens with `system/init`, so a process writes one `init` per turn. (`turns/streamed-prompt-uuids`)
- A message with a `uuid` gets `command_lifecycle` frames naming it in `command_uuid`: `queued`, `started`, and then `completed` after its turn's result, or `cancelled`. The SDK yields them unchanged, though `sdk.d.ts` does not declare the kind. (`turns/streamed-prompt-uuids`, `turns/priority-now-during-tool`)
- The turn's `system/init` lists the message's uuid in `user_message_uuids`. The turn's first `assistant` frame and its `result` carry it in `user_message_uuid` and `user_message_uuids`. (`turns/streamed-prompt-uuids`)
- A string prompt, or a streamed message without a `uuid`, gets no `command_lifecycle` and no `user_message_uuid`. (`turns/text-reply`, `turns/hold-and-release`)
- `includePartialMessages: true` adds `--include-partial-messages` to argv. The model call then gives `system/status` with `status: "requesting"`, then `stream_event` frames for `message_start`, `content_block_start` and `content_block_delta`. The block's `assistant` frame comes next, before its `content_block_stop`, and `message_delta` and `message_stop` follow. The SDK yields every `stream_event`. (`turns/partial-messages`)
- A message with `shouldQuery: false` gets a turn with no model call: `system/init`, then `result/success` with `num_turns` 0, `result` `""`, `stop_reason` null and no `terminal_reason`. (`turns/should-query-false`)
- Two messages written back to back each run as their own turn. The second is `queued` as soon as the first is `started`, and starts after the first's result. Two results come before one `idle`. (`turns/queued-prompts`)
- The SDK yields `system/local_command_output` unchanged. The scripted CLI writes it, because no command reached it with the fake API. (`turns/local-command-output`)

## Results

- A turn that ends normally gives `result/success` with `terminal_reason: "completed"`. (`turns/text-reply`)
- `maxTurns: 1` adds `--max-turns=1` to argv. A turn whose first reply calls a tool ends with `result/error_max_turns`, `is_error: true`, `num_turns` 2, `terminal_reason: "max_turns"` and one line in `errors`. (`turns/max-turns`)
- `maxBudgetUsd` adds `--max-budget-usd=<value>` to argv. A turn whose cost passes it ends with `result/error_max_budget_usd` and `terminal_reason: "budget_exhausted"`. (`turns/max-budget`)
- `outputFormat` with a JSON schema adds `--json-schema=<schema>` to argv. After five `StructuredOutput` calls that fail the schema, the turn ends with `result/error_max_structured_output_retries`, `num_turns` 6 and `terminal_reason: "structured_output_retry_exhausted"`. (`turns/structured-output-retries`)
- After each of those three error results the CLI writes `idle` and exits 1. The SDK yields the result, then the query throws an `Error` with `errorClass: "error_result"`. (`turns/max-turns`, `turns/max-budget`, `turns/structured-output-retries`)

## A second message during a turn

The SDK writes a second message at once, whatever its `priority`. What happens next is the CLI's choice. The table shows what the CLI did with a second message sent while the session was idle, while the first turn's Bash call waited on its `can_use_tool` answer, and while a background subagent worked after the first turn's result.

| `priority` | While idle | During a tool's permission ask | While a background subagent works |
| --- | --- | --- | --- |
| `now` | Runs as the next turn. (`turns/priority-now-while-idle`) | Aborts the turn. The CLI cancels the open ask with `control_cancel_request` and marks the first message `cancelled`. The turn ends with `result/success`, `terminal_reason: "aborted_tools"` and the call in `permission_denials`. The second message then runs as its own turn, and one `idle` follows both results. (`turns/priority-now-during-tool`) | Starts at once and runs as its own turn. The subagent keeps working. (`turns/priority-now-during-subagent`) |
| `next` | Runs as the next turn. (`turns/priority-next-while-idle`) | Folds into the turn. The second message is `started` after the tool result, and the model's next reply answers it. One result comes, with `num_turns` 2 and both uuids in `user_message_uuids`. The second message is `completed` before the first. (`turns/priority-next-during-tool`) | Starts at once and runs as its own turn. (`turns/priority-next-during-subagent`) |
| `later` | Runs as the next turn. (`turns/priority-later-while-idle`) | Waits for the turn to finish, then runs as its own turn with no `idle` between. Two results come before one `idle`. (`turns/priority-later-during-tool`) | Starts at once and runs as its own turn. (`turns/priority-later-during-subagent`) |

- While a background subagent works, the CLI writes no `idle` after the first turn's result. A second message at any priority still starts at once, runs its own turn to its own `result` and folds into nothing. When the subagent ends, the CLI starts a turn by itself, and `idle` comes only after that turn's result. A message sent at `later` therefore does not wait behind background work. (`turns/priority-now-during-subagent`, `turns/priority-next-during-subagent`, `turns/priority-later-during-subagent`)
- A message sent at `next` while a Bash call runs folds into the turn the same way: `queued` at once, `started` after the tool result, and one `result` with both uuids. (`turns/priority-next-during-running-tool`)
- A message sent at `next` while the turn's last reply streams has no later step to join. It is `started` after the turn's `result` and runs as its own turn, and one `idle` follows both results. (`turns/priority-next-during-text`)
- When the CLI cancels an ask, the SDK aborts the callback's signal, and the callback records an `abort`. An answer the callback gives after the cancel still goes to the CLI, which ignores it. (`turns/priority-now-during-tool`)
