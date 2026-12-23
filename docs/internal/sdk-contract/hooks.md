# Hooks

How the SDK at the pin runs `hooks` callbacks, shows shell hooks and answers the hook requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## The SDK registers callbacks in initialize

- The `initialize` request carries `hooks`: for each event, each matcher group as `{matcher, hookCallbackIds}`, with no `matcher` when the group has none. The SDK numbers callbacks `hook_0`, `hook_1`, … in the order the option lists events and groups. (`hooks/tool-lifecycle-events`)
- The CLI calls a callback with a `hook_callback` control request carrying `callback_id` and `input`; the SDK passes `input` to the callback and writes its return as a `success` control response. (`hooks/tool-lifecycle-events`)
- A callback that returns `null` is answered too, `success` with `response: null`. (`hooks/null-answer`)
- A callback that returns `undefined`, as a function with no `return` does, is answered `success` with no `response` key. (`hooks/undefined-answer`)
- The real CLI takes neither as a hook output: for each it writes a line to stderr and `system/informational` with `tag` `hook_callback_failed`, and the tool still runs. (`hooks/null-and-undefined-answers-cli`)
- A callback that throws makes the SDK write an `error` control response with the thrown message. The CLI writes `system/informational` with `tag` `hook_callback_failed`, and the tool still runs. (`hooks/callback-throws`)
- A matcher group's `onFailure` goes in `initialize` beside its `hookCallbackIds`. With `onFailure: 'block'` the SDK holds the first user line until the `initialize` answer, where without it the line follows `initialize` at once (`hooks/callback-throws`). When that group's callback throws, the SDK answers `error` as above, and the CLI blocks the tool: an error `tool_result` refused by the hook, `hook_callback_failed`, and a `result` `success` listing the call in `permission_denials`. (`hooks/on-failure-block`)
- With `onFailure: 'block'`, an `initialize` answer without `hook_on_failure_supported`, or with `hooks_applied: false`, makes the SDK refuse the session. It writes no prompt, and the query fails with an `Error` that has no `errorClass`. The scripted CLI answers. (`hooks/on-failure-block-unsupported`, `hooks/on-failure-block-not-applied`) The SDK ends stdin and signals the CLI as after an [MCP refusal](lifecycle.md#start-fails-on-an-exit-a-timeout-or-a-refusal). (`hooks/on-failure-block-not-applied-stubborn-cli`)
- Under `startup()` the same refusal rejects `startup()` with an `Error` that has no `errorClass`. (`hooks/startup-on-failure-block-unsupported`)

## Each HookEvent reaches a callback

The fake model and the real CLI reach these events:

- `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`, `PostToolUse`, `PostToolBatch`, `MessageDisplay` and `Stop`, in that order, for a turn with one asked Bash call. `PermissionRequest` is called while the `can_use_tool` ask is open, and both are answered. (`hooks/tool-lifecycle-events`)
- `PostToolUseFailure`, in place of `PostToolUse`, when the tool fails; its input carries `error` and `is_interrupt`. (`hooks/post-tool-use-failure`)
- `SubagentStart` and `SubagentStop` around a subagent, with its `agent_id` and `agent_type`. (`hooks/subagent-start-stop`)
- `PreCompact`, then `SessionStart` with `source` `compact`, then `PostCompact` with `compact_summary`, for `/compact`. (`hooks/compact-events`)
- `StopFailure` when the turn ends on an API error, with `error` and `last_assistant_message`. Before it, the CLI writes `system/model_fallback` with `trigger` `last_resort`, `original_model` and `fallback_model`, and sends the request again on the fallback model. A fallback model that fails too falls back in turn: Opus 5.6 to Opus 5.5, then to Opus 5. (`hooks/stop-failure`)
- `PreModelSwitch` and `PostModelSwitch` around `setModel` during a turn, with `from_model` and `to_model`. (`hooks/model-switch`)
- `UserPromptExpansion` for a project slash command, and `PreSkillShellCommand` before a skill's shell line, with `settingSources: ['project']`, which adds `--setting-sources=project`. (`hooks/project-settings-events`)
- `Interrupt` after `interrupt()` stops a turn. (`interrupt/during-text`)

The scripted CLI sends the other sixteen, one `hook_callback` each, and the SDK answers each with its callback's return: `ConfigChange`, `CwdChanged`, `DirectoryAdded`, `Elicitation`, `ElicitationResult`, `FileChanged`, `InstructionsLoaded`, `Notification`, `PermissionDenied`, `SessionEnd`, `Setup`, `TaskCompleted`, `TaskCreated`, `TeammateIdle`, `WorktreeCreate` and `WorktreeRemove`. Their inputs follow each event's `HookInput` type in `sdk.d.ts`, not a recording. (`hooks/scripted-unreached-events`)

## A callback's answer steers the CLI

- `PreToolUse` answering `decision: 'block'` with a `reason` stops the tool: the model gets an error `tool_result` naming the hook and the reason, and the `result` lists the call in `permission_denials`. (`hooks/pre-tool-use-block`)
- `PreToolUse` answering `permissionDecision: 'deny'` in `hookSpecificOutput` does the same with `permissionDecisionReason`. (`hooks/pre-tool-use-deny`)
- `PreToolUse` answering `permissionDecision: 'defer'` ends the turn before the tool runs: `result` `success` with `stop_reason` and `terminal_reason` `tool_deferred`. (`hooks/pre-tool-use-defer`)
- `PreToolUse` answering `permissionDecision: 'ask'` with `updatedInput` makes the CLI ask `can_use_tool` about the new input, with `decision_reason_type` `hook`. (`hooks/pre-tool-use-ask-updated-input`)
- `additionalContext` in `hookSpecificOutput` from `PostToolUse` reaches the model's next request. The same answer from `UserPromptSubmit` lets the turn go on. (`hooks/additional-context`)
- `continue: false` from `PostToolUse` ends the turn after the tool result: `result` `success` with `terminal_reason` `hook_stopped`. (`hooks/continue-false`)
- `UserPromptSubmit` answering `decision: 'block'` stops the prompt before any model request: the CLI writes `system/informational` with `prevent_continuation` and a `prompt_hook_notice`, then a `result`. (`hooks/user-prompt-block`)
- `Stop` answering `decision: 'block'` sends the reason back to the model as a user message, and the turn goes on. After nine blocks in a row the CLI ends the turn anyway, with `system/informational` and `system/notification`. (`hooks/stop-block`)
- `PostToolUse` answering `async: true` with `asyncTimeout` lets the turn go on to its `result`. (`hooks/async-answer`)

## Shell hooks show only with includeHookEvents

- `settings` given as an object adds `--settings` followed by the object as JSON. (`hooks/shell-hook-events`)
- A shell hook from `settings` runs with no `hook_callback`. Without `includeHookEvents` the CLI writes nothing about it. (`hooks/shell-hook-without-events`)
- `includeHookEvents` adds `--include-hook-events`; the CLI then writes `system/hook_started`, `system/hook_progress` with the output so far, and `system/hook_response` with `output`, `exit_code` and `outcome`. (`hooks/shell-hook-events`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `hook_callback` naming a `callback_id` the SDK did not register: an error answer, `"error":"No hook callback found for ID: <callback_id>"`, with no `error_code`. (probe `hooks/probe-wire.control_request-hook_callback`)
