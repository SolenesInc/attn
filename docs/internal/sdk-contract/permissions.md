# Permissions

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the permission requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each answer probe has the scripted CLI send the request, then a `can_use_tool` that the `canUseTool` callback answers, so a request with no answer by the end of the session is silent rather than late.

- `can_use_tool`: the SDK calls `canUseTool` and answers `success` with the callback's answer and `toolUseID` set to the request's `tool_use_id`, `""` when the request's is empty. Two asks in a row get two answers in order. (probe `permissions/probe-wire.control_request-can_use_tool`)
- `set_permission_mode`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `permissions/probe-wire.control_request-set_permission_mode`)
