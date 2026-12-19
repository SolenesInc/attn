# MCP

How the SDK at the pin (0.3.353, CLI 2.1.353) gives the CLI MCP servers and carries what they ask for. Each statement cites the scenario or probe that shows it.

## Servers reach the CLI in `initialize`

- A `stdio`, `http` or `sse` entry of `Options.mcpServers` goes to the CLI unchanged in the `initialize` request's `mcpServers`. The CLI connects to the server itself and asks `canUseTool` before each call, naming the server with `source: "dynamic"`. (`mcp/stdio-tool-and-resource`, `mcp/http-tool-and-resource`, `mcp/sse-tool`)
- With `mcpServersDelivery: "argv"` and `strictMcpConfig: true`, `initialize` carries no `mcpServers`; the servers go in `--mcp-config <json>` and `--strict-mcp-config` is added. (`mcp/argv-delivery-strict`)

## An in-process server runs in the SDK

- For an `sdk` entry, the SDK connects to the server instance itself and sends the CLI only its name in `sdkMcpServers` and the server's `initialize` and `tools/list` results in `sdkMcpServerManifests`. The tool's `inputSchema` there is the JSON Schema the server declared. (`mcp/sdk-tool`)
- The CLI calls the tool with an `mcp_message` control request whose `message` is the JSON-RPC `tools/call`. The SDK answers with `{mcp_response: <the server's JSON-RPC response>}`, compared exactly. `canUseTool` names the server with `source: "sdk"`. (`mcp/sdk-tool`)
- A server that `createSdkMcpServer({name, tools})` builds from `tool(name, description, shape, handler)` with a zod shape gives the manifest `serverInfo` `{name, version: "1.0.0"}` and `capabilities.tools.listChanged: true`. Each tool's `inputSchema` is the shape as draft-07 JSON Schema, with `$schema`, `type`, `properties` and `required`, and the tool carries `execution: {taskSupport: "forbidden"}`. With the manifest, the CLI sends no `initialize` or `tools/list` through `mcp_message`; its first is the `tools/call`, which the SDK answers with the handler's result. (`mcp/create-sdk-server`)
- When a handler throws, the SDK answers `tools/call` with a result, not a JSON-RPC error: `{content: [{type: "text", text: <the error's message>}], isError: true}`. The CLI gives the model an `is_error` tool result, yields `tool_use_result: "Error: <the error's message>"` and sets `tool_result_meta.mcp_error_source: "downstream_error"`. (`mcp/create-sdk-server`)
- A tool the model calls that the manifest does not list never reaches the SDK: the CLI sends neither `can_use_tool` nor `mcp_message`, and answers the tool use itself with an `is_error` result and `tool_result_meta.call_ended: "target_unavailable"`. (`mcp/create-sdk-server`) A `tools/call` that names a tool the server lacks gets a result too, `{content: [{type: "text", text: "MCP error -32602: Tool <name> not found"}], isError: true}`. (`mcp/create-sdk-server-unknown-tool`, scripted CLI, since the real CLI sent no such call here)

## Query methods for MCP

Each method sends one control request and returns its response.

- `mcpServerStatus()` sends `mcp_status` and returns its `mcpServers`: each server's config, `scope`, `source`, `status`, `transport`, and `serverInfo` and `tools` while connected. (`mcp/server-methods`)
- `readMcpResource(server, uri)` sends `mcp_read_resource` and returns the server's `contents` for a `ui://` URI. Any other scheme is refused with a control error, and the call throws `control_request_failed`. (`mcp/server-methods`)
- `toggleMcpServer(server, enabled)` sends `mcp_toggle` and returns nothing; a disabled server shows `status: "disabled"` with no tools. (`mcp/server-methods`)
- `reconnectMcpServer(server)` sends `mcp_reconnect` and returns nothing. (`mcp/server-methods`)
- `setMcpServers(servers)` sends `mcp_set_servers` with the full set and returns `{added, removed, errors}`. (`mcp/server-methods`)
- The SDK sends a server whose `type` is `""` or `null` as given, though changelog 0.3.352#10 says it refuses one. The CLI answers `success` with the server's name in `errors` and nothing added or removed, and the call resolves with that. (`mcp/set-servers-empty-type`)
- An `sdk` server goes to `setMcpServers` as `{type: "sdk", name}` only. The CLI replaces the set: the earlier in-process server is in `removed` and the new one in `added`. The CLI then reaches the new one through `mcp_message` requests, `initialize`, `notifications/initialized` and `tools/list`, each once the one before is answered and also while the turn's reply is held, and the SDK answers them from the instance. Once `tools/list` is answered, `mcpServerStatus()` lists only the new one, `connected`, with its `serverInfo` and tools. (`mcp/set-servers-in-process`)
- `setMcpServers` resolves with the CLI's answer and does not wait for the new in-process server's handshake: it resolves while the server holds its answer to `initialize`, and a `mcpServerStatus()` then lists the server as `pending`, with no `serverInfo` or tools. (`mcp/set-servers-in-process-status-before-handshake`)
- `setMcpPermissionModeOverride(server, mode)` sends `set_mcp_permission_mode_override` with `serverName` and `mode`, a mode or `null`, and returns `{}`. (`mcp/server-methods`)

## Elicitation

- A server's `elicitation/create` reaches the SDK as an `elicitation` control request with `mcp_server_name`, `message`, `mode`, `requested_schema` and `property_order`. The SDK calls `onElicitation` with `{serverName, message, mode, requestedSchema}` and answers with what it returns, such as `{action: "accept", content}` or `{action: "decline"}`. (`mcp/elicitation-accepted`, `mcp/elicitation-declined`)
- With no `onElicitation`, the SDK answers `{action: "decline"}` itself. (`mcp/elicitation-no-handler`)
- An `onElicitation` that returns `null` writes no answer: the request stays open while the permission ask after it is answered, through the end of stdin. (`mcp/elicitation-null-answer`)
- A url-mode request carries `url` and `elicitation_id` instead of a schema. When the server then sends `notifications/elicitation/complete`, the CLI emits `system/elicitation_complete` with `mcp_server_name` and `elicitation_id`. (`mcp/elicitation-url-complete`)

## User dialogs

The real CLI sent no `request_user_dialog` in any run here, so these scenarios run the scripted CLI and cite the `sdk.d.ts` declaration.

- `Options.supportedDialogKinds` goes to the CLI in `initialize`. The SDK calls `onUserDialog` with `{dialogKind, payload}` and the request id, and answers with what it returns. (`mcp/user-dialog-answered`)
- With no `onUserDialog`, the SDK writes no answer: stdin carries no `control_response` for the request through the turn's `result`, the end of stdin and the CLI's exit. (`mcp/user-dialog-no-handler`)
- An `onUserDialog` that returns `null` writes no answer either, while the permission ask after it is answered. (`mcp/user-dialog-null-answer`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `mcp_message` naming a server the query was not given: an error answer, `"error":"SDK MCP server not found: <server_name>"`, with no `error_code`. (probe `mcp/probe-wire.control_request-mcp_message`)
- `elicitation` with no `onElicitation` option: `success` with `{"action":"decline"}`. (probe `mcp/probe-wire.control_request-elicitation`)
- `request_user_dialog` with no `onUserDialog` option: no answer through the end of the session, while the permission ask after it is answered. (probe `mcp/probe-wire.control_request-request_user_dialog`)
- `mcp_read_resource`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `mcp/probe-wire.control_request-mcp_read_resource`)
- `mcp_reconnect`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `mcp/probe-wire.control_request-mcp_reconnect`)
- `mcp_set_servers`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `mcp/probe-wire.control_request-mcp_set_servers`)
- `mcp_status`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `mcp/probe-wire.control_request-mcp_status`)
- `mcp_toggle`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `mcp/probe-wire.control_request-mcp_toggle`)
