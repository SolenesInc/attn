# Kinds

How the SDK at the pin (0.3.353, CLI 2.1.353) yields the stdout kinds that neither turns, frames nor context cover. Each statement cites the scenario that shows it. The SDK yields every kind on this page unchanged and in order, as `frames.md` states for every frame the SDK does not consume.

## Kinds the CLI wrote

- `/clear` sent as a message runs a turn with no model call. The CLI writes `conversation_reset` with a new `new_conversation_id`, `trigger: "clear"` and the message's uuid in `user_message_uuid`, then `system/background_tasks_changed`, then the turn's `system/init`. The turn ends with `result/success`, `num_turns` 0, `total_cost_usd` 0 and an empty `modelUsage`. (`kinds/clear-conversation`)
- `/goal <condition>` sets a goal the CLI checks each time the model stops. The CLI writes an `assistant` frame confirming the goal. While the check says the goal is not met, it adds a synthetic user message with the check's feedback, and the model answers again. After nine checks block the turn from ending, the CLI writes `system/informational` with `level: "warning"` and `system/notification` with `key: "stop-hook-block-cap"` and `priority: "high"`, both with the same text. The turn then ends with `result/success`, `num_turns` 10 and `result` `""`. No `active_goal` frame comes. (`kinds/goal-not-met`)
- A reply that starts with a thinking block gives one `system/thinking_tokens` frame with `estimated_tokens` and `estimated_tokens_delta`. (`turns/thinking-reply`)

## Kinds only the scripted CLI wrote

No scenario reached the kinds in this table with the fake API, so the scripted CLI writes each one as `sdk.d.ts` declares it.

- The SDK yields each kind below unchanged and in order when it comes between a turn's `assistant` frame and its result, and the run still ends at the result and `idle`. (`kinds/declared-kinds`)

| Kind | `sdk.d.ts` declaration |
| --- | --- |
| `active_goal` | `SDKActiveGoalMessage` |
| `tool_progress` | `SDKToolProgressMessage` |
| `tool_use_summary` | `SDKToolUseSummaryMessage` |
| `system/files_persisted` | `SDKFilesPersistedEvent` |
| `system/memory_recall` | `SDKMemoryRecallMessage` |
| `system/mirror_error` | `SDKMirrorErrorMessage` |
| `system/worker_shutting_down` | `SDKWorkerShuttingDownMessage` |
| `system/control_request_progress` | `SDKControlRequestProgressMessage` |
| `prompt_suggestion` | `SDKPromptSuggestionMessage` |
