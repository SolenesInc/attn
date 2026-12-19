# Control

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the control requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each answer probe has the scripted CLI send the request, then a `can_use_tool` that the `canUseTool` callback answers, so a request with no answer by the end of the session is silent rather than late.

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
