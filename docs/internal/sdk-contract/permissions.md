# Permissions

How the SDK at the pin asks the caller before a tool runs, what each answer does, and how it answers the permission requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## The CLI asks through `can_use_tool`

- With `canUseTool` set, the SDK adds `--permission-prompt-tool=stdio` to the argv, and the CLI asks with a `can_use_tool` control request carrying `tool_name`, `display_name`, `input`, `description`, `tool_use_id` and `permission_suggestions`. Session state goes to `requires_action` before the ask and back to `running` once it is answered. (`permissions/deny-with-message`)
- The SDK writes the callback's answer as a `success` control response and adds `toolUseID`, the ask's `tool_use_id`. (`permissions/deny-with-message`)
- The callback's options carry the ask's members under camelCase names: `suggestions` (from `permission_suggestions`), `blockedPath`, `mcpServer`, `decisionReason`, `decisionReasonType`, `decisionReasonCode`, `serverPolicyAskOnly`, `planFloorAskOnly`, `checkedCallAskOnly`, `askOnlyFalseCause`, `turnInOwnWords`, `title`, `displayName`, `description`, `defaultToNo`, `nonBlocking`, `promptQuestion`, `promptDetail`, `autoModeUnchecked`, `suppressAlwaysAllowRule`, `managedRulesOnly`, `noSandbox`, `protectedFile`, `linkOutside` (`path` and `landing`), `commandReason`, `askRuleSource`, `toolWarning`, `toolUseID`, `agentID` (from `agent_id`), `plugin`, `requiresUserInteraction`, `serverPrompt`, `computerFolder` (`path` and `computer_name`) and `matchedAskRule` with `source`, `toolName` and `ruleContent`, plus `requestId`, the request's id. `nonBlocking`, `autoModeUnchecked`, `managedRulesOnly` and `noSandbox` are passed only when true, and `turnInOwnWords` only when both `server_policy_ask_only` and `turn_in_own_words` are true. `classifier_approvable` is not passed, true or false. A `non_blocking` ask still reaches the callback, and its answer is written. The scripted CLI asks. (`permissions/ask-every-member`, `permissions/ask-extended-context`)
- `allow` without `updatedInput` goes out as `{behavior: "allow", toolUseID}`; the SDK adds no input. A `toolUseID` in the callback's answer is replaced by the ask's `tool_use_id`. The scripted CLI asks. (`permissions/allow-answer-forms`)
- `allow` with `updatedInput` runs the tool with that input, not the model's. (`permissions/allow-updated-input`)
- `allow` with `updatedPermissions` adding a session rule runs the tool, and the next matching call in the session runs with no ask. (`permissions/allow-updated-permissions`)
- `deny` with a `message` gives the model an error `tool_result`; the turn goes on and its `result` is `success`, listing the call in `permission_denials`. (`permissions/deny-with-message`)
- `deny` with `interrupt: true` ends the turn: an error `tool_result`, a user message marking the interrupt, and `result` `error_during_execution` with `terminal_reason` `aborted_tools`. The CLI exits 1 after stdin ends, and the query throws. (`permissions/deny-with-interrupt`)
- A callback that returns nothing writes no answer; the ask stays open until an interrupt cancels it with a `control_cancel_request`, and the turn ends as with `deny` and `interrupt: true`. (`permissions/null-answer-then-interrupt`)
- Two Read calls outside the working folder in one model reply are asked at once, the second before the first is answered. The SDK writes each answer when its callback returns, so answers can arrive in the reverse order, and the CLI matches each by `request_id`. (`permissions/two-asks-reverse-order`)

## The permission mode decides who answers

- `permissionMode` becomes `--permission-mode=<mode>` in the argv. (`permissions/mode-accept-edits`)
- `default` asks for a Bash call. (`permissions/deny-with-message`)
- `acceptEdits` runs a Write in the working folder with no ask. (`permissions/mode-accept-edits`)
- `bypassPermissions` with `allowDangerouslySkipPermissions` adds `--allow-dangerously-skip-permissions`, and a Bash call runs with no `canUseTool` set. (`permissions/mode-bypass`)
- `auto` runs `touch marker` with no ask. `askWhenAutoModeCannotCheck` goes to the CLI in the `initialize` request. (`permissions/mode-auto`)
- `dontAsk` refuses the call with no ask: the CLI writes `system/permission_denied` with `decision_reason_type` `mode`, then an error `tool_result`, and the `result` lists the call in `permission_denials`. (`permissions/mode-dont-ask`)
- `plan` sends `planModeInstructions` in the `initialize` request. (`permissions/mode-plan`)
- `permissionPrompts: 'none'` adds `--permission-prompts=none`; the CLI refuses an ask the way `dontAsk` does, with `decision_reason_type` `asyncAgent`. (`permissions/prompts-none`)
- `permissionPromptToolName` replaces `stdio` in `--permission-prompt-tool`, and the CLI asks that MCP tool instead of the caller: a `deny` from the tool gives the model an error `tool_result` with the tool's message. (`permissions/prompt-tool-name`)

## setPermissionMode changes the mode mid-session

- `setPermissionMode(mode)` sends `set_permission_mode` and resolves with the CLI's `{mode}`; the CLI also writes `system/status` with the new `permissionMode`. (`permissions/set-permission-mode`)
- After `setPermissionMode('acceptEdits')`, the next turn's Write runs. Switching to `plan` and back to `default` answers the same way. (`permissions/set-permission-mode`)

## Rules allow or remove tools before any ask

- `allowedTools` becomes `--allowedTools=<rules>`; a Bash call matching `Bash(touch:*)` runs in `default` mode with no `canUseTool` set. (`permissions/allowed-tools`)
- `disallowedTools` becomes `--disallowedTools=<tools>`; the model's call to a removed tool gets an error `tool_result` and no ask, and the `result` lists no denial. (`permissions/disallowed-tools`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `can_use_tool`: the SDK calls `canUseTool` and answers `success` with the callback's answer and `toolUseID` set to the request's `tool_use_id`, `""` when the request's is empty. Two asks in a row get two answers in order. (probe `permissions/probe-wire.control_request-can_use_tool`)
- `set_permission_mode`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `permissions/probe-wire.control_request-set_permission_mode`)
