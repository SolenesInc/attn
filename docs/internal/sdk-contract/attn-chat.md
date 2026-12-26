# attn chat

How the SDK at the pin runs a chat with the options attn passes. Each statement cites the scenario that shows it. Every `attn-chat` scenario starts the CLI with `startup()` and these options: `model: "opus"`, `effort: "high"`, `permissionMode: "auto"` where the run calls no tool (see Start), a `canUseTool` that allows each call with its input unchanged, `allowDangerouslySkipPermissions`, `allowedTools` with attn's five approved tools, `disallowedTools: ["AskUserQuestion"]`, attn's HTTP MCP server `attn` with the header `Authorization: Bearer ${ATTN_AGENT_CREDENTIAL}`, the `claude_code` system prompt preset with an `append`, `includePartialMessages`, `settings: {idleCompaction: false}`, and `title: "attn chat"` on a query that starts a session. [sdk-parity.md](../sdk-parity.md) says how the environment differs from production.

## Start

- The options become argv `--effort=high --model=opus --permission-prompt-tool=stdio --allowedTools=mcp__attn__attn_record,mcp__attn__skill,mcp__attn__ask,mcp__attn__tell,mcp__attn__say --disallowedTools=AskUserQuestion --permission-mode=auto --allow-dangerously-skip-permissions --include-partial-messages --await-initialize --settings {"idleCompaction":false}` after the stream-json flags. The MCP servers and the appended system prompt travel in the `initialize` request, as `mcpServers` and `appendSystemPrompt`, with the header text unexpanded. (`attn-chat/text`)
- A settings file names the mode a session starts in with `permissions.defaultMode`: the user's (`$CLAUDE_CONFIG_DIR/settings.json`, else `~/.claude/settings.json`) and the folder's `.claude/settings.json` and `.claude/settings.local.json`, not a parent folder's. The CLI ignores `auto` and `bypassPermissions` in the folder's files. With no `--permission-mode` the CLI starts in the mode a setting names, and in `default` when none does; `--permission-mode` overrides every setting. Where auto mode is unavailable, under `disableAutoMode` or on a model without it such as `claude-haiku-4-5`, `--permission-mode=auto` starts in `default`. attn always passes the chat's own mode ([claude.md](../harnesses/claude.md#permissions)), which overrides every settings file's `defaultMode`. `permissions.disableBypassPermissionsMode: "disable"` still applies: a YOLO chat then starts in `default`, where the CLI asks and attn says yes. (probes BUG-660e5f8 on seed s-wamere, probe on seed s-q96m8t)
- Auto mode refuses in the runs' environment every call its server check must judge ([sdk-parity.md](../sdk-parity.md)), so the scenarios whose run calls a tool (`tool-call`, `edit`, `failed-tool`, `interrupt-during-tool`, `steer`, `background-command`, `two-runs-one-batch`, `subagent`) were recorded in `default`, which a folder's `.claude/settings.json` names, while attn's chat passes `acceptEdits` or `bypassPermissions` for them. The scenarios that call no tool start in auto. (`attn-chat/text`, `attn-chat/tool-call`)
- The CLI expands `${ATTN_AGENT_CREDENTIAL}` in the header from its own environment: the fake `attn` server received `Bearer sdk-parity-credential` on each of its four requests. (`attn-chat/text`, probe on seed s-9mh681)
- `startup()` resolves once the CLI answers `initialize`; the first prompt goes to stdin after that answer. (`attn-chat/text`)

## A turn

- A text reply runs `session_state_changed` `running`, `system/init`, `system/status`, the stream events, `assistant`, `result` `success`, then `session_state_changed` `idle`. (`attn-chat/text`)
- A thinking reply adds `system/thinking_tokens` after the thinking block's `content_block_start`. Each block arrives as its own `assistant` message, written before that block's `content_block_stop`. (`attn-chat/thinking`)
- A tool call that needs permission sends `can_use_tool` while the state is `requires_action`; once the SDK answers, the state goes back to `running` and the tool result arrives as a `user` message. (`attn-chat/tool-call`)
- An edit asks only for `Edit`: the `Read` before it runs without a `can_use_tool`. (`attn-chat/edit`)
- A read-only command that fails runs without a `can_use_tool`, its `tool_result` has `is_error: true`, and the turn goes on to a `success` result. (`attn-chat/failed-tool`)
- A message sent at `priority: "next"` while a command runs joins the turn: `command_lifecycle` `queued`, then `started` after the command's result, a reply that answers it, and one `result`. (`attn-chat/steer`)
- A message attn writes itself carries `client_composed: true` on stdin, and the CLI runs it as an ordinary turn. (`attn-chat/catch-up`)

## Background work

- A background command sends `background_tasks_changed` and `task_started`, and the turn ends with `result` and `idle` while it runs. When it ends, `task_updated`, `task_notification` `completed` and `background_tasks_changed` follow, and the CLI starts a turn of its own: `running`, `system/init`, a reply, `result`, `idle`, with nothing on stdin. (`attn-chat/background-command`)
- A `task_notification` that arrives while a turn runs makes the CLI start the next run right after that turn's `result`: `result`, `system/init`, a reply, `result`, with no `idle` between the two results and one `idle` after the second (F15). (`attn-chat/two-runs-one-batch`)
- An `Agent` call starts its subagent in the background. The main turn ends with `result` and no `idle`; the subagent's `assistant` carries `parent_tool_use_id`, and its request to the model is a lane of its own marked `cc_is_subagent=true`. Its `task_notification` starts a main turn, and `idle` follows that turn's `result`. (`attn-chat/subagent`)

## Compaction and interrupt

- `/compact` sent as a user message compacts on the `compact` lane: `system/status` `compacting`, `system/init`, `compact_boundary` with `trigger: "manual"` and the token counts, a synthetic `user` message holding the summary, a replayed `user` message with `local_command_run`, a `status` with `compact_result: "success"`, then a `result` `success` with `num_turns: 0`. (`attn-chat/compaction`)
- attn interrupts with `cancelQueued: true`, which adds `cancel_queued: true` to the request. During a running command the call returns `{still_queued: []}`. The command's task ends with `task_notification` `stopped`; its `tool_result` has `is_error: true` and `tool_result_meta` `call_ended: "stopped_during_run"`; a synthetic `user` text marks the interrupt; the `result` is `error_during_execution` with `stop_reason: "tool_use"`. The query then fails with `error_result` and the CLI exits 1 after stdin ends. (`attn-chat/interrupt-during-tool`)

## Model errors

- A refusal (`stop_reason: "refusal"`) yields `system/informational` at level `notice` and a synthetic `user` message with `refusal_retry: true` and `refused_message_id`; the CLI retries once on the same model, and the turn ends with `success`. attn passes no `fallbackModel`, so no fallback model shows. (`attn-chat/refusal-retry`)
- A 429 carrying the `anthropic-ratelimit-unified-*` headers yields `system/api_retry` with `error: "rate_limit"`, `error_status: 429`, `attempt: 1` and `max_retries: 10`, and no `rate_limit_event`; the retry succeeds. (`attn-chat/rate-limit`)
- A 401 with `x-should-retry: false` yields a synthetic `assistant` (model `<synthetic>`) with `error: "authentication_failed"`, then a `result` with subtype `success`, `is_error: true`, `api_error_status: 401` and `terminal_reason: "api_error"`. The query fails with `error_result`, and the CLI exits 1. (`attn-chat/signed-out`)

## Resume

- `resume` with an earlier chat's session id adds `--resume=<id>`, and the next request to the model carries the earlier exchange. (`attn-chat/resume`)
- `resume` with an id the CLI has no transcript for gets no `initialize` answer: the CLI writes a `result` `error_during_execution` for that session id and writes `No conversation found with session ID: <id>` to stderr, exits 1, sends the model nothing, and `startup()` rejects with `error_result` and `startupFailureReason: "resume_target_not_found"`. (`attn-chat/lost-session`)

## attn's entrypoint

Each scenario was recorded again with the SDK's default entrypoint, `sdk-ts`. Argv, stdin, the stdout kinds and their order, and the yielded, callback, call and error channels match. `CLAUDE_CODE_ENTRYPOINT=attn` changes:

- the `user-agent` (`external, attn`) and the `cc_entrypoint` of the billing line in the system prompt;
- the built-in agents: `claude-code-guide` is listed only with `attn`;
- the CLI-written context in the first user message, about 1 KB longer with `attn`.

Receipt: `record --entrypoint sdk-ts` on every `attn-chat` scenario, ten identical runs each, compared with the committed recordings on ai-sandbox (Linux), 2026-12-19. The per-channel differences are on seed s-9mh681.
