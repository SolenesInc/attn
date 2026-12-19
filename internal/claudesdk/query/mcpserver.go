package query

import (
	"context"
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

// CreateSdkMcpServerOptions is createSdkMcpServer's options. Version defaults to 1.0.0 (mcp/create-sdk-server);
// Instructions is what initialize returns for the model; AlwaysLoad sets _meta["anthropic/alwaysLoad"] on each tool;
// Timeout is the server's tool-call timeout in milliseconds, which its entry carries to the CLI (sdk.d.ts on
// CreateSdkMcpServerOptions and McpSdkServerConfig).
type CreateSdkMcpServerOptions struct {
	Name         string
	Version      claudesdk.Opt[string]
	Instructions claudesdk.Opt[string]
	Tools        []SdkMcpToolDefinition
	AlwaysLoad   claudesdk.Opt[bool]
	Timeout      claudesdk.Opt[float64]
}

// SdkMcpToolDefinition is one tool of an in-process server, as tool() builds it. InputSchema is the JSON Schema of
// the tool's arguments, an object schema, which the server lists as draft-07, as the SDK lists a zod shape. Handler
// answers a call with a CallToolResult; its error becomes an error result the model reads.
type SdkMcpToolDefinition struct {
	Name        string
	Description string
	InputSchema json.RawMessage
	Annotations json.RawMessage
	Meta        claudesdk.Record[json.RawMessage]
	Handler     func(ctx context.Context, args json.RawMessage) (json.RawMessage, error)
}

// Tool is tool(): a tool definition from its name, description, argument schema and handler.
func Tool(name, description string, inputSchema json.RawMessage, handler func(ctx context.Context, args json.RawMessage) (json.RawMessage, error)) SdkMcpToolDefinition {
	return SdkMcpToolDefinition{Name: name, Description: description, InputSchema: inputSchema, Handler: handler}
}

// CreateSdkMcpServer is createSdkMcpServer(): an in-process server to give Options.McpServers or setMcpServers. The
// CLI reaches it through mcp_message, and the query answers from the server.
func CreateSdkMcpServer(o CreateSdkMcpServerOptions) claudesdk.McpServerConfig {
	entry := claudesdk.Record[any]{{Key: "type", Value: "sdk"}, {Key: "name", Value: o.Name}}
	if timeout, ok := o.Timeout.Get(); ok {
		entry = append(entry, claudesdk.Field[any]{Key: "timeout", Value: timeout})
	}
	raw, _ := json.Marshal(entry)
	return claudesdk.McpServerConfig{JSON: raw, Instance: sdkMcpServer{o}}
}

// jsonSchemaDraft07 is the $schema the SDK puts on each tool's inputSchema (mcp/create-sdk-server).
const jsonSchemaDraft07 = "http://json-schema.org/draft-07/schema#"

type sdkMcpServer struct{ o CreateSdkMcpServerOptions }

type sdkMcpMessage struct {
	ID     json.RawMessage `json:"id"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
}

// Answer answers initialize, tools/list and tools/call as the SDK's server does (mcp/create-sdk-server,
// mcp/create-sdk-server-unknown-tool); a notification gets nothing.
func (s sdkMcpServer) Answer(ctx context.Context, message json.RawMessage) (json.RawMessage, error) {
	var m sdkMcpMessage
	if err := json.Unmarshal(message, &m); err != nil {
		return nil, err
	}
	if len(m.ID) == 0 {
		return nil, nil
	}
	var result any
	switch m.Method {
	case "initialize":
		result = s.initialize(m.Params)
	case "tools/list":
		result = s.list()
	case "tools/call":
		result = s.call(ctx, m.Params)
	default:
		return mcpReply(m.ID, "error", map[string]any{"code": -32601, "message": "Method not found"}), nil
	}
	return mcpReply(m.ID, "result", result), nil
}

func mcpReply(id json.RawMessage, key string, value any) json.RawMessage {
	b, _ := json.Marshal(claudesdk.Record[any]{{Key: "jsonrpc", Value: "2.0"}, {Key: "id", Value: id}, {Key: key, Value: value}})
	return b
}

func (s sdkMcpServer) initialize(params json.RawMessage) any {
	var p struct {
		ProtocolVersion string `json:"protocolVersion"`
	}
	_ = json.Unmarshal(params, &p)
	r := claudesdk.Record[any]{
		{Key: "protocolVersion", Value: p.ProtocolVersion},
		{Key: "capabilities", Value: map[string]any{"tools": map[string]any{"listChanged": true}}},
		{Key: "serverInfo", Value: map[string]string{"name": s.o.Name, "version": s.o.Version.Or("1.0.0")}},
	}
	if instructions, ok := s.o.Instructions.Get(); ok {
		r = append(r, claudesdk.Field[any]{Key: "instructions", Value: instructions})
	}
	return r
}

func (s sdkMcpServer) list() any {
	tools := make([]claudesdk.Record[any], len(s.o.Tools))
	for i, t := range s.o.Tools {
		entry := claudesdk.Record[any]{
			{Key: "name", Value: t.Name},
			{Key: "description", Value: t.Description},
			{Key: "inputSchema", Value: draft07(t.InputSchema)},
		}
		if len(t.Annotations) > 0 {
			entry = append(entry, claudesdk.Field[any]{Key: "annotations", Value: t.Annotations})
		}
		meta := append(claudesdk.Record[json.RawMessage]{}, t.Meta...)
		if s.o.AlwaysLoad.Or(false) {
			meta = append(meta, claudesdk.Field[json.RawMessage]{Key: "anthropic/alwaysLoad", Value: json.RawMessage("true")})
		}
		if len(meta) > 0 {
			entry = append(entry, claudesdk.Field[any]{Key: "_meta", Value: meta})
		}
		tools[i] = append(entry, claudesdk.Field[any]{Key: "execution", Value: map[string]string{"taskSupport": "forbidden"}})
	}
	return map[string]any{"tools": tools}
}

// draft07 is an object schema with $schema first, unless it names its own.
func draft07(schema json.RawMessage) any {
	var fields claudesdk.Record[json.RawMessage]
	if json.Unmarshal(schema, &fields) != nil {
		return schema
	}
	if _, ok := fields.Get("$schema"); ok {
		return fields
	}
	draft, _ := json.Marshal(jsonSchemaDraft07)
	return append(claudesdk.Record[json.RawMessage]{{Key: "$schema", Value: draft}}, fields...)
}

func (s sdkMcpServer) call(ctx context.Context, params json.RawMessage) any {
	var p struct {
		Name      string          `json:"name"`
		Arguments json.RawMessage `json:"arguments"`
	}
	_ = json.Unmarshal(params, &p)
	for _, t := range s.o.Tools {
		if t.Name != p.Name {
			continue
		}
		result, err := t.Handler(ctx, p.Arguments)
		if err != nil {
			return errorResult(err.Error())
		}
		return result
	}
	return errorResult("MCP error -32602: Tool " + p.Name + " not found")
}

// errorResult is the CallToolResult a failed call gets, not a JSON-RPC error (mcp/create-sdk-server).
func errorResult(text string) any {
	return claudesdk.Record[any]{
		{Key: "content", Value: []map[string]string{{"type": "text", "text": text}}},
		{Key: "isError", Value: true},
	}
}
