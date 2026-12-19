# Spawn

How the SDK at the pin (0.3.353, CLI 2.1.353) starts the CLI: its command line, its environment, its working directory, and the options it refuses before it starts one. Each statement cites the scenario or the sweep case (`corpus/sweep.jsonl`) that shows it. The sweep holds every `Options` value alone and beside each other field.

## Options become flags after the stream flags

- Every CLI starts with `--output-format stream-json --verbose --input-format stream-json`. Options add flags after these, and `executableArgs` go before them. (scenario `spawn/debug-and-extra-args`)
- A value flag joins its value with `=`: `--model=`, `--fallback-model=`, `--effort=`, `--max-turns=`, `--max-budget-usd=`, `--task-budget=<total>`, and `--betas=` with the betas joined by commas. Together they come in the order effort, max turns, max budget, task budget, model, betas, fallback model. (scenario `spawn/model-and-limits`)
- A list value is joined with commas and never escaped, so an entry holding a comma reads as two: `disallowedTools: ["-x", "a,b=c"]` becomes `--disallowedTools=-x,a,b=c`. (sweep `disallowedTools#1`)
- An empty string adds no flag for `model`, `fallbackModel`, `effort`, `agent`, `debugFile`, `resume`, `resumeSessionAt`, `sessionId` and `permissionPromptToolName`. `maxTurns: 0` adds none either. An empty `projectConfigRoot` or `resumeDropsTurn` adds its flag with an empty value. (sweep `model#2`, `maxTurns#1`, `projectConfigRoot#2`)
- `thinking` maps to flags before `--effort=`: `adaptive` to `--thinking=adaptive`, `enabled` with `budgetTokens` to `--max-thinking-tokens=<n>` and without them to `--thinking=adaptive`, and `disabled` to `--thinking=disabled`. A `display` adds `--thinking-display=<display>`, except on `disabled`. `maxThinkingTokens: 0` alone gives `--thinking=disabled`. Beside `thinking`, `thinking` wins. (scenario `spawn/thinking-forms`)
- `thinking` `enabled` with `budgetTokens: 0` gives `--max-thinking-tokens=0`. (scenario `spawn/thinking-enabled-zero-budget`)
- `tools` as a list gives `--tools=<names>`, an empty list `--tools=`, and the `claude_code` preset `--tools=default`. `outputFormat` gives `--json-schema=<schema JSON>` and the same schema as `jsonSchema` in initialize. `toolAliases` goes in initialize only. (scenario `spawn/tools-and-output`)
- `includePartialMessages: true` gives `--include-partial-messages`. `forwardSubagentText` and `promptSuggestions` go in initialize. (scenario `spawn/stream-options`)
- Each `additionalDirectories` entry gives its own `--add-dir=<entry>` as written, relative paths unresolved. (scenario `spawn/cwd-and-directories`)
- `debugFile` gives `--debug-file=<path>` and `debug: true` gives `--debug`. (scenario `spawn/debug-and-extra-args`)
- `extraArgs` adds each key, in insertion order after every other flag, as `--<key>` with its value as the next argument, and a `null` value as a bare switch. (scenario `spawn/debug-and-extra-args`)
- An `extraArgs` value that starts with `-` is joined as `--<key>=<value>` instead, an empty key gives a bare `--`, and an empty value stays as an empty argument. (sweep `extraArgs#1`, `extraArgs#2`)
- `executable` changes nothing when the CLI is a native binary. (scenario `spawn/debug-and-extra-args`)
- `projectConfigRoot` gives `--project-config-root=<path>` as written. The CLI exits 1 on a relative path, and the query throws `process_exited_nonzero` with `exitCode` 1. (scenario `spawn/relative-project-config-root`)
- `mcpServers` with `mcpServersDelivery: 'argv'` gives `--mcp-config` and `{"mcpServers": {...}}` as the next argument. With `'initialize'` the servers go in initialize as `mcpServers` and the CLI starts with `--await-initialize`. The CLI's initialize answer then carries `mcp_servers_applied: true`. (scenario `spawn/mcp-servers-by-argv`)
- Without `mcpServersDelivery`, external servers go by initialize. An in-process server from `createSdkMcpServer` goes in initialize as a name in `sdkMcpServers`, without `--await-initialize`. (sweep `mcpServers#0`, `mcpServers#2`)
- An http or sse server's `tools` policies go in initialize as given, every `permission_policy` and `org_max_permission` value among them. (sweep `mcpServers#4`)
- `canUseTool` gives `--permission-prompt-tool=stdio`. (sweep `canUseTool#0`)

## The system prompt goes in initialize

- A string or a list goes in initialize as the `systemPrompt` list. Without the option, the list holds one empty string. A `custom` prompt goes the same way, and its `snapshot` as `systemPromptSnapshot`. The `claude_code` preset sends no `systemPrompt`: its `append` goes as `appendSystemPrompt`, `excludeDynamicSections` as itself, and `snapshot` as `systemPromptSnapshot`. (scenario `spawn/system-prompt-forms`)

## An env option replaces the parent's environment

- With no `env` option the CLI inherits the parent's environment, and the SDK adds `BUN_ENABLE_CRASH_REPORTING=0`, `CLAUDE_AGENT_SDK_VERSION=<sdk version>`, `CLAUDE_CODE_SDK_READS_SESSION_STATE=1` and `NoDefaultCurrentDirectoryInExePath=1`. An inherited `CLAUDE_CODE_ENTRYPOINT` stays, and the CLI names it in its User-Agent. (scenario `spawn/model-and-limits`)
- An `env` option replaces the parent's environment: a variable only the parent holds is gone. The SDK sets `CLAUDE_CODE_ENTRYPOINT=sdk-ts` when the option has none, adds the three variables above but not `NoDefaultCurrentDirectoryInExePath`, removes `NODE_OPTIONS` and `DEBUG`, and keeps empty values and `CLAUDE_AGENT_SDK_CLIENT_APP`, which the CLI adds to its User-Agent. (scenario `spawn/env-replaces-parent`)
- A `BUN_ENABLE_CRASH_REPORTING` the caller sets wins over the SDK's `0`, inherited from the parent or given in an `env` option. Without an `env` option the SDK's `NoDefaultCurrentDirectoryInExePath=1` replaces an inherited value. An `env` option's own `NoDefaultCurrentDirectoryInExePath` reaches the CLI as given. (scenario `spawn/caller-sets-crash-reporting-and-exe-path`)
- The caller's `CLAUDE_AGENT_SDK_VERSION` in an `env` option wins over the SDK's. A key that matches `CLAUDE_CODE_SDK_READS_SESSION_STATE` in any letter case stops the SDK from adding it. `CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES` and `CLAUDE_CODE_QUESTION_PREVIEW_FORMAT` in the option reach the CLI. (scenario `spawn/env-replaces-parent`)
- From a parent that is itself a Claude Code session, the CLI inherits that session's variables and its `CLAUDE_CODE_ENTRYPOINT=cli`, and reports `sdk-cli` in its User-Agent. The SDK removes the inherited `CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES`, `CLAUDE_CODE_QUESTION_EXTENDED`, `DEBUG` and `NODE_OPTIONS`, and keeps `CLAUDE_CODE_QUESTION_PREVIEW_FORMAT`. (scenario `spawn/host-session-parent`)
- `toolConfig.askUserQuestion.previewFormat` sets `CLAUDE_CODE_QUESTION_PREVIEW_FORMAT`. (scenario `spawn/tools-and-output`) It wins over a value inherited from the parent and over one given in an `env` option. (scenario `spawn/question-preview-format-from-option-and-env`)
- The SDK removes an inherited `CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS`. One given in an `env` option reaches the CLI. (scenario `spawn/inherited-question-optional-descriptions`)
- `enableFileCheckpointing: true` sets `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true`. (scenario `sessions/rewind-files`)

## cwd moves the CLI, and the spawn hook gets the same command

- `cwd` sets the CLI's working directory, resolved against the caller's. A `cwd` that does not exist throws `executable_launch_failed` with `code: ENOENT`, and a `pathToClaudeCodeExecutable` that does not exist throws `executable_not_found`. Neither starts a CLI. (scenario `spawn/cwd-and-directories`, sweep `cwd#2`, `pathToClaudeCodeExecutable#1`)
- `spawnClaudeCodeProcess` receives the executable as `command`, the flags as `args`, the working directory, the full environment and an abort signal, the same command line and environment the SDK spawns itself. (scenario `spawn/spawn-hook`)

## startup() sends initialize before any prompt

- `startup()` starts the CLI at once, sets `CLAUDE_CODE_SDK_READS_STARTUP_MARKS=1`, and sends initialize before any prompt. (scenario `spawn/startup-entry`)
- `startup()` sets `CLAUDE_CODE_SDK_READS_STARTUP_MARKS` only when it is unset: a value inherited from the parent or given in an `env` option reaches the CLI as it is. `query()` keeps an inherited value too. (scenario `spawn/startup-marks-caller-set`)
- When the CLI has not answered initialize within `startupTimeout`, `startup()` throws `initialize_timeout` with `startupHooksOpen: 0` and `startupMark: "none"`, and the SDK ends the CLI's stdin. (scenario `spawn/startup-budget-expires`)

## Some options are refused before a CLI starts

- `query()` throws before it starts a CLI on any of these: a `fallbackModel` equal to `model`, a `pluginDelivery`, `settingsDelivery` or `mcpServersDelivery` that is neither `argv` nor `initialize`, `supportedDialogKinds` without `onUserDialog`, a `settings` file path beside `sandbox`, and `permissionPromptToolName` beside `canUseTool`. (scenario `spawn/refused-options`)
- It also throws on an abort controller already aborted (`errorClass: aborted`), and on a `sessionStore` beside `enableFileCheckpointing` or `persistSession: false`. (sweep `abortController#1`, `enableFileCheckpointing+sessionStore#0`, `persistSession+sessionStore#0`)
