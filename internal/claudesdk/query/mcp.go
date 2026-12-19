package query

import (
	"context"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/claudesdk"
)

// McpServerStatus is mcpServerStatus(): each MCP server's status, as the CLI reports it.
func (q *Query) McpServerStatus() (json.RawMessage, error) { return q.Call("mcpServerStatus") }

// ReadMcpResource is readMcpResource(): one ui:// resource of a server the CLI dialed.
func (q *Query) ReadMcpResource(serverName, uri string) (json.RawMessage, error) {
	return q.Call("readMcpResource", serverName, uri)
}

// ToggleMcpServer is toggleMcpServer(): it enables or disables a server.
func (q *Query) ToggleMcpServer(serverName string, enabled bool) error {
	_, err := q.Call("toggleMcpServer", serverName, enabled)
	return err
}

// ReconnectMcpServer is reconnectMcpServer().
func (q *Query) ReconnectMcpServer(serverName string) error {
	_, err := q.Call("reconnectMcpServer", serverName)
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
	return q.Call("setMcpServers", servers)
}

// SetMcpPermissionModeOverride is setMcpPermissionModeOverride(): mode "default" or "auto" pins a server's
// permission mode, null clears it.
func (q *Query) SetMcpPermissionModeOverride(serverName string, mode claudesdk.Null[string]) (json.RawMessage, error) {
	return q.Call("setMcpPermissionModeOverride", serverName, mode)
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
