package query

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/claudesdk"
)

// McpServerStatus is mcpServerStatus(): each MCP server's status, as the CLI reports it.
func (q *Query) McpServerStatus() (json.RawMessage, error) { return q.mcpCall("mcpServerStatus") }

// ReadMcpResource is readMcpResource(): one ui:// resource of a server the CLI dialed.
func (q *Query) ReadMcpResource(serverName, uri string) (json.RawMessage, error) {
	return q.mcpCall("readMcpResource", serverName, uri)
}

// ToggleMcpServer is toggleMcpServer(): it enables or disables a server.
func (q *Query) ToggleMcpServer(serverName string, enabled bool) error {
	_, err := q.mcpCall("toggleMcpServer", serverName, enabled)
	return err
}

// ReconnectMcpServer is reconnectMcpServer().
func (q *Query) ReconnectMcpServer(serverName string) error {
	_, err := q.mcpCall("reconnectMcpServer", serverName)
	return err
}

// SetMcpServers is setMcpServers(): it replaces the servers earlier calls set, and returns {added, removed, errors}.
// An in-process server goes as {type: "sdk", name}, and the query answers the CLI's messages for it from its instance
// (mcp/set-servers-in-process).
func (q *Query) SetMcpServers(servers claudesdk.Record[claudesdk.McpServerConfig]) (json.RawMessage, error) {
	q.mu.Lock()
	q.addInstances(servers)
	q.mu.Unlock()
	return q.mcpCall("setMcpServers", servers)
}

func (q *Query) addInstances(servers claudesdk.Record[claudesdk.McpServerConfig]) {
	for _, f := range servers {
		if f.Value.InProcess() && f.Value.Instance != nil {
			q.instances[f.Key] = f.Value.Instance
		}
	}
}

// SetMcpPermissionModeOverride is setMcpPermissionModeOverride(): mode "default" or "auto" pins a server's
// permission mode, null clears it.
func (q *Query) SetMcpPermissionModeOverride(serverName string, mode claudesdk.Null[string]) (json.RawMessage, error) {
	return q.mcpCall("setMcpPermissionModeOverride", serverName, mode)
}

func (q *Query) mcpCall(method string, args ...any) (json.RawMessage, error) {
	answer, err := q.Call(method, args...)
	var refused *claudesdk.ControlError
	if errors.As(err, &refused) {
		return nil, &mcpRefusal{refused}
	}
	return answer, err
}

// mcpRefusal is the CLI's refusal of an MCP method's request, as the SDK throws it (mcp/server-methods, the
// readMcpResource of a fake:// resource).
type mcpRefusal struct{ *claudesdk.ControlError }

func (e *mcpRefusal) Unwrap() error { return e.ControlError }

func (e *mcpRefusal) Kind() claudesdk.ErrorKind {
	return claudesdk.ErrorKind{Name: "Error", Fields: claudesdk.Record[any]{{Key: "errorClass", Value: "control_request_failed"}}}
}

// onElicitation answers with the caller's onElicitation; without one the core declines.
func (q *Query) onElicitation() callback {
	if q.options.OnElicitation == nil {
		return nil
	}
	return callback(q.options.OnElicitation)
}

// mcpAck is what the SDK answers a message its in-process server answers with nothing, a notification or a
// response: an empty JSON-RPC result with id 0, as recordings/mcp/set-servers-in-process answers
// notifications/initialized.
var mcpAck = json.RawMessage(`{"jsonrpc":"2.0","result":{},"id":0}`)

// mcpMessage hands a message from the CLI to the in-process server it names, and answers with the server's reply.
// The core refuses a message for a server the query has no instance of.
func (q *Query) mcpMessage() callback {
	return func(ctx context.Context, input json.RawMessage) (json.RawMessage, error) {
		var in struct {
			ServerName string          `json:"serverName"`
			Message    json.RawMessage `json:"message"`
		}
		if err := json.Unmarshal(input, &in); err != nil {
			return nil, err
		}
		q.mu.Lock()
		server, ok := q.instances[in.ServerName]
		q.mu.Unlock()
		if !ok {
			return nil, fmt.Errorf("SDK MCP server not found: %s", in.ServerName)
		}
		reply, err := server.Answer(ctx, in.Message)
		if err != nil || reply != nil {
			return reply, err
		}
		return mcpAck, nil
	}
}

// onUserDialog answers with the caller's onUserDialog; without one the dialog gets no answer, as the SDK leaves it
// for another client or the CLI's deadline.
func (q *Query) onUserDialog() callback {
	if q.options.OnUserDialog == nil {
		return nil
	}
	return callback(q.options.OnUserDialog)
}
