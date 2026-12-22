# Interrupt

How the SDK at the pin (0.3.353, CLI 2.1.353) stops a turn with `interrupt()` and a task with `stopTask()`, and answers the interrupt requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## interrupt() stops the turn in every phase

- `includePartialMessages: true` adds `--include-partial-messages`, and the CLI writes each streaming event of a reply as a `stream_event` message, so a caller can interrupt mid-reply. (`interrupt/during-text`)
- `interrupt()` sends an `interrupt` control request and resolves with the CLI's answer, `{still_queued: []}` when no message waits. (`interrupt/when-idle`)
- A message that waits when the turn stops survives a plain `interrupt()`: the answer names its uuid in `still_queued`, and the CLI runs it as the next turn after the stopped turn's `result`. (`interrupt/with-queued-message`)
- `interrupt({cancelQueued: true})` sends `cancel_queued: true`. The CLI writes `command_lifecycle` `cancelled` for the waiting message, names its uuid in the answer's `cancelled`, and runs nothing after the stopped turn. (`interrupt/cancel-queued-message`)
- When idle, the CLI answers and nothing else happens: no `result`, and the CLI exits 0 once stdin ends. (`interrupt/when-idle`)
- During streamed text, the CLI answers at once, writes the partial `assistant` message and the stream's closing events, a user message marking the interrupt, then `result` `error_during_execution` with `terminal_reason` `aborted_streaming`. A registered `Interrupt` hook is called before the `result`. (`interrupt/during-text`)
- During a running Bash call, the CLI stops the task (`system/task_notification` with `status` `stopped`), writes an error `tool_result`, a user message marking the interrupt, and `result` `error_during_execution` with `terminal_reason` `aborted_tools`. (`interrupt/during-tool`)
- During a pending `can_use_tool` ask, the CLI writes `control_cancel_request` naming the ask's `request_id` before its interrupt answer. The SDK aborts the signal it gave `canUseTool`, and the callback's later answer is still written. The turn ends as during a tool, with the call in `permission_denials`. (`interrupt/during-pending-ask`)
- The same holds when a `PreToolUse` hook ran before the ask. (`hooks/pre-tool-use-then-interrupt`)
- During a background subagent, with the subagent's reply and the main thread's next reply both streaming, the CLI kills the subagent's task (`system/task_updated` with `status` `killed`, then `system/task_notification` `stopped`) before it answers, then writes a user message marking the interrupt on the main thread and on the subagent's, and `result` `error_during_execution` with `terminal_reason` `aborted_streaming`. (`interrupt/during-subagent`)
- After an interrupt that ends a turn, the CLI exits 1 once stdin ends, and the query throws. (`interrupt/during-tool`)
- Called just before `close()` at session start, `interrupt()` writes nothing to the CLI and rejects with a `query_closed` transport error; the CLI exits 0. (`interrupt/before-close-at-start`) The same holds with `mcpServers`, with `settingsDelivery: 'initialize'` and with an `onFailure: 'block'` hook (changelog 0.3.349#6): stdin ends before the `initialize` answer with no interrupt written. (`interrupt/before-close-at-start-with-mcp`, `interrupt/before-close-at-start-with-settings-initialize`, `interrupt/before-close-at-start-with-block-hook`)
- Called at once on a stream prompt with nothing else pending, `interrupt()` is written right behind `initialize`, before its answer. The CLI answers it after the `initialize` answer, and the call resolves `{still_queued: []}`. (`interrupt/before-answer`)

## stopTask() stops one task

- `stopTask(taskId)` sends `stop_task` with `task_id` and resolves `undefined` once the CLI answers `success` with `{}`. (`interrupt/stop-background-bash`)
- For a background Bash task, the CLI writes `system/task_updated` with `status` `killed`, `system/task_notification` `stopped` and `system/background_tasks_changed` with no tasks before its answer, and no turn follows. (`interrupt/stop-background-bash`)
- For an unknown id, the CLI answers `success` with `{}` all the same. (`interrupt/stop-unknown-task`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `interrupt`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `interrupt/probe-wire.control_request-interrupt`)
- `stop_task`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `interrupt/probe-wire.control_request-stop_task`)
