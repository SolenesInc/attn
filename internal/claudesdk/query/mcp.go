package query

import (
	"context"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/claudesdk"
)

func (q *Query) McpServerStatus() (json.RawMessage, error) { return q.Call("mcpServerStatus") }

func (q *Query) ReadMcpResource(serverName, uri string) (json.RawMessage, error) {
	return q.Call("readMcpResource", serverName, uri)
}

func (q *Query) ToggleMcpServer(serverName string, enabled bool) error {
	_, err := q.Call("toggleMcpServer", serverName, enabled)
	return err
}

func (q *Query) ReconnectMcpServer(serverName string) error {
	_, err := q.Call("reconnectMcpServer", serverName)
	return err
}

func (q *Query) SetMcpServers(servers claudesdk.Record[claudesdk.McpServerConfig]) (json.RawMessage, error) {
	q.mu.Lock()
	q.addInstances(servers)
	q.mu.Unlock()
	return q.Call("setMcpServers", servers)
}

func (q *Query) addInstances(servers claudesdk.Record[claudesdk.McpServerConfig]) {
	for _, f := range servers {
		if f.Value.InProcess() && f.Value.Instance != nil {
			q.instances[f.Key] = f.Value.Instance
		}
	}
}

func (q *Query) SetMcpPermissionModeOverride(serverName string, mode claudesdk.Null[string]) (json.RawMessage, error) {
	return q.Call("setMcpPermissionModeOverride", serverName, mode)
}

func (q *Query) onElicitation() callback {
	if q.options.OnElicitation == nil {
		return nil
	}
	return callback(q.options.OnElicitation)
}

// recordings/mcp/set-servers-in-process answers notifications/initialized with it.
var mcpAck = json.RawMessage(`{"jsonrpc":"2.0","result":{},"id":0}`)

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

func (q *Query) onUserDialog() callback {
	if q.options.OnUserDialog == nil {
		return nil
	}
	return callback(q.options.OnUserDialog)
}
