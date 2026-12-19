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
// It takes servers the CLI runs or dials; what the SDK sends for an in-process one is not recorded yet.
func (q *Query) SetMcpServers(servers claudesdk.Record[claudesdk.McpServerConfig]) (json.RawMessage, error) {
	for _, f := range servers {
		if f.Value.InProcess() {
			return nil, fmt.Errorf("claudesdk: setMcpServers: the in-process server %s is not ported", f.Key)
		}
	}
	return q.mcpCall("setMcpServers", servers)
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

// onElicitation answers with the caller's onElicitation, or declines as the SDK does without one.
func (q *Query) onElicitation() callback {
	if q.options.OnElicitation == nil {
		return declineElicitation
	}
	return callback(q.options.OnElicitation)
}

func declineElicitation(context.Context, json.RawMessage) (json.RawMessage, error) {
	return claudesdk.ElicitationDecline, nil
}

// onUserDialog answers with the caller's onUserDialog; without one the dialog gets no answer, as the SDK leaves it
// for another client or the CLI's deadline.
func (q *Query) onUserDialog() callback {
	if q.options.OnUserDialog == nil {
		return nil
	}
	return callback(q.options.OnUserDialog)
}
