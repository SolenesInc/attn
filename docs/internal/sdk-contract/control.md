# Control

How the SDK at the pin (0.3.353, CLI 2.1.353) runs the `Query` methods that read the `initialize` answer or send a control request, and answers the control requests a CLI sends it. Each statement cites the scenario, fixture or probe that shows it.

## Read methods answer from the initialize response

- `initializationResult()`, `accountInfo()`, `supportedCommands()`, `supportedModels()` and `supportedAgents()` send no control request; each resolves with its part of the CLI's `initialize` answer. (`control/read-methods`)

## Methods that send a control request resolve with the CLI's answer

- `readFile(path)` sends `read_file` and resolves with the CLI's `absPath`, `contents`, `lossy` and `requested_path`. (`control/read-file`)
- `readFile` with `max_bytes` adds it to the request; the CLI cuts `contents` to that many bytes and adds `truncated: true`. (`control/read-file`)
- `readFile` with `encoding: 'base64'` adds it to the request; the CLI answers base64 `contents` and `encoding`, without `lossy`. (`control/read-file`)
- When the CLI answers `read_file` with an `error`, for a missing file or a path outside the working folder, `readFile` resolves `null`. (`control/read-file`)
- `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET(opts)` sends `get_usage` with the options given, such as `skip_behaviors`, and resolves with the CLI's answer. (`control/usage`)
- `setMaxThinkingTokens(n)` sends `set_max_thinking_tokens` with `max_thinking_tokens`, `null` included, and `thinking_display` when given. It resolves `undefined` once the CLI answers `success`. (`control/set-max-thinking-tokens`)
- `seedReadState(path, mtime)` sends `seed_read_state` and resolves `undefined`; a later Edit of that file runs. (`control/seed-read-state`)

## setModel switches the model for the next request

- `setModel(model)` sends `set_model` with `model` and resolves `undefined` once the CLI answers `success` with `{model}`. The next turn's requests carry the new model. (`permissions/allow-bash-then-set-model`)
- During a turn, the CLI calls `PreModelSwitch` before it answers and `PostModelSwitch` after; the request already streaming keeps the old model. (`hooks/model-switch`)

## Calls in flight do not wait for each other

- Two methods called without awaiting write both requests before either answer arrives. Each call resolves with the answer carrying its `request_id`, whatever order the caller awaits them in. (`control/two-calls-in-flight`)

## reinitialize repeats the initialize request

- `reinitialize()` writes a second `initialize` request, the same as the first, and resolves with the CLI's answer. When idle, the CLI also writes `system/background_tasks_changed`. (`control/reinitialize-idle`)
- With an ask pending, the answer lists it in `pending_permission_requests`. The SDK does not call `canUseTool` again; the first call's answer still settles the ask. (`control/reinitialize-pending-ask`)
- When the answer lists in `pending_permission_requests` an ask the caller never received, the SDK calls `canUseTool` with it, `requestId` set to the listed `request_id`, and writes the answer to that id. `reinitialize()` resolves with the inner `response`. The scripted CLI answers. (`control/reinitialize-redelivers-unseen-ask`)

## The CLI reports command changes unasked

- With project settings, reading a file in a subfolder that holds its own `.claude/skills` makes the CLI write `system/commands_changed` with the full command list. (`control/commands-changed`)

## get_settings is attn's addition

- The CLI answers `get_settings` with `effective`, `sources`, `served_settings_state` and `applied`; `applied` holds the model and effort in force. No reference method sends it, so the answer is a fixture, not a recording. (fixture `control/get-settings`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- The SDK answers a control request whose subtype it does not handle from the CLI with `{"type":"control_response","response":{"subtype":"error","request_id":<the request's>,"error":"Unsupported control request subtype: <subtype>","error_code":"unsupported_request"}}`, and goes on answering later requests. Stdin, which carries the answer, compares exactly, so the port writes this text. (probe `control/probe-wire.control_request-initialize`)
- It answers so for each of these subtypes:

  - `cancel_async_message` (probe `control/probe-wire.control_request-cancel_async_message`)
  - `file_suggestions` (probe `control/probe-wire.control_request-file_suggestions`)
  - `get_binary_version` (probe `control/probe-wire.control_request-get_binary_version`)
  - `get_hooks_listing` (probe `control/probe-wire.control_request-get_hooks_listing`)
  - `get_session_cost` (probe `control/probe-wire.control_request-get_session_cost`)
  - `get_settings` (probe `control/probe-wire.control_request-get_settings`)
  - `get_task_output` (probe `control/probe-wire.control_request-get_task_output`)
  - `get_usage` (probe `control/probe-wire.control_request-get_usage`)
  - `initialize` (probe `control/probe-wire.control_request-initialize`)
  - `list_models` (probe `control/probe-wire.control_request-list_models`)
  - `list_permission_rules` (probe `control/probe-wire.control_request-list_permission_rules`)
  - `mcp_call` (probe `control/probe-wire.control_request-mcp_call`)
  - `read_file` (probe `control/probe-wire.control_request-read_file`)
  - `register_repo_root` (probe `control/probe-wire.control_request-register_repo_root`)
  - `rename_session` (probe `control/probe-wire.control_request-rename_session`)
  - `seed_read_state` (probe `control/probe-wire.control_request-seed_read_state`)
  - `set_color` (probe `control/probe-wire.control_request-set_color`)
  - `set_has_subscribers` (probe `control/probe-wire.control_request-set_has_subscribers`)
  - `set_max_thinking_tokens` (probe `control/probe-wire.control_request-set_max_thinking_tokens`)
  - `set_model` (probe `control/probe-wire.control_request-set_model`)
