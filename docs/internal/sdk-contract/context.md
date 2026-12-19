# Context

How the SDK at the pin (0.3.353, CLI 2.1.353) shows compaction, context usage and the usage fields of a result, and answers the context requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Compaction

- `/compact` sent as a message runs a turn that compacts. The CLI writes `system/status` with `status: "compacting"`, then `system/status` with `status: null` and `compact_result: "success"`, then `system/init` and `system/compact_boundary`. A synthetic user message (`isSynthetic: true`) with the summary follows, then a user message holding `<local-command-stdout>` with `isReplay: true`, though argv has no `--replay-user-messages`. The turn ends with `result/success`, `num_turns` 0 and `stop_reason` null. (`context/manual-compact`)
- `compact_boundary` carries `compact_metadata` with `trigger`, `pre_tokens`, `post_tokens`, `cumulative_dropped_tokens` and `duration_ms`, and a `logical_parent_uuid`. A manual compaction has `trigger: "manual"`. (`context/manual-compact`)
- When the last reply's usage reports a context past `autoCompactThreshold`, the CLI compacts at the start of the next turn, before it calls the model for the new message. After `system/init` come `status: "compacting"` (with `compact_output_chars`), `status: null` with `compact_result: "success"`, `compact_boundary` and the synthetic summary message. No replayed `<local-command-stdout>` message comes. The model's answer follows, and the result has `num_turns` 2. (`context/automatic-compact`)
- An automatic compaction has `trigger: "auto"`, `pre_tokens` above the threshold (980,009 for a reported context of 980,000), and `preserved_segment` and `preserved_messages` naming the new message's uuid, which it keeps. (`context/automatic-compact`)

## getContextUsage

- `Query.getContextUsage()` writes `{"request_id":"…","type":"control_request","request":{"subtype":"get_context_usage"}}` and resolves to the answer's `response` object. The SDK writes the request at once, even before the `initialize` answer, and the CLI answers it after that answer. (`context/get-context-usage`)
- `getContextUsage({detail: 'summary'})` adds `"detail":"summary"` to the request. The CLI's answer holds the same fields as without it, and the call resolves to its `response`. (`context/get-context-usage-summary`)
- The answer holds `categories`, `totalTokens`, `maxTokens`, `rawMaxTokens`, `percentage`, `model`, `autoCompactThreshold`, `isAutoCompactEnabled`, `autocompactSource` and breakdowns by memory files, MCP tools, agents, skills, slash commands and messages. For `claude-opus-5-5` on this CLI, `maxTokens` is 1,000,000 and `autoCompactThreshold` 967,000, before and after a turn. (`context/get-context-usage`)

## Usage fields

- A result's `usage` covers its own turn. `modelUsage`, per model, and `total_cost_usd` are totals for the process so far: two one-call turns give `inputTokens` 1,200 then 2,400 and `total_cost_usd` 0.00484 then 0.00968. (`turns/streamed-prompt-uuids`)
- A turn with no model call, such as one for a `shouldQuery: false` message, reports zero `usage`. (`turns/should-query-false`)
- A compaction turn also reports zero `usage`, but its summary request counts in `modelUsage` and `total_cost_usd`: 2,400 input tokens and 0.00968 after one turn and a compaction. (`context/manual-compact`)
- `/clear` resets the totals: its result has `total_cost_usd` 0 and an empty `modelUsage`. (`kinds/clear-conversation`)
- `modelUsage` gives each model's `contextWindow` (1,000,000) and `maxOutputTokens` (128,000) after a turn that reached the model. (`turns/streamed-prompt-uuids`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `get_context_usage`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `context/probe-wire.control_request-get_context_usage`)