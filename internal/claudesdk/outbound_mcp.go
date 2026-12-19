package claudesdk

import (
	"encoding/json"
	"fmt"
	"slices"
)

type McpReadResourceRequest struct {
	ServerName string `json:"serverName"`
	URI        string `json:"uri"`
}

func (McpReadResourceRequest) Subtype() string { return "mcp_read_resource" }

type McpReconnectRequest struct {
	ServerName string `json:"serverName"`
}

func (McpReconnectRequest) Subtype() string { return "mcp_reconnect" }

// McpSetServersRequest replaces the servers the session's earlier setMcpServers calls and in-process servers gave
// the CLI. Each entry goes as the caller wrote it.
type McpSetServersRequest struct {
	Servers Record[McpServerConfig] `json:"servers"`
}

func (McpSetServersRequest) Subtype() string { return "mcp_set_servers" }

type McpStatusRequest struct{}

func (McpStatusRequest) Subtype() string { return "mcp_status" }

type McpToggleRequest struct {
	ServerName string `json:"serverName"`
	Enabled    bool   `json:"enabled"`
}

func (McpToggleRequest) Subtype() string { return "mcp_toggle" }

// SetMcpPermissionModeOverrideRequest pins a server's permission mode, "default" or "auto", or clears it with null.
type SetMcpPermissionModeOverrideRequest struct {
	ServerName string       `json:"serverName"`
	Mode       Null[string] `json:"mode"`
}

func (SetMcpPermissionModeOverrideRequest) Subtype() string {
	return "set_mcp_permission_mode_override"
}

// methodArgs decodes a method's JSON arguments into their Go values, in order; a missing argument keeps its zero.
func methodArgs(method string, args []json.RawMessage, into ...any) error {
	for i, arg := range args {
		if i >= len(into) {
			return fmt.Errorf("claudesdk: %s takes %d arguments, not %d", method, len(into), len(args))
		}
		if err := json.Unmarshal(arg, into[i]); err != nil {
			return fmt.Errorf("claudesdk: argument %d of %s: %w", i, method, err)
		}
	}
	return nil
}

func callMcpServerStatus(s *State, ref string, args []json.RawMessage, to Effects) error {
	if err := methodArgs("mcpServerStatus", args); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: McpStatusRequest{}}, to)
	return nil
}

// resultMcpServerStatus is the answer's mcpServers list (mcp/server-methods).
func resultMcpServerStatus(response json.RawMessage) (json.RawMessage, error) {
	var r struct {
		McpServers json.RawMessage `json:"mcpServers"`
	}
	if err := json.Unmarshal(response, &r); err != nil {
		return nil, err
	}
	return r.McpServers, nil
}

func callReadMcpResource(s *State, ref string, args []json.RawMessage, to Effects) error {
	var r McpReadResourceRequest
	if err := methodArgs("readMcpResource", args, &r.ServerName, &r.URI); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: r}, to)
	return nil
}

func resultReadMcpResource(response json.RawMessage) (json.RawMessage, error) { return response, nil }

func callReconnectMcpServer(s *State, ref string, args []json.RawMessage, to Effects) error {
	var r McpReconnectRequest
	if err := methodArgs("reconnectMcpServer", args, &r.ServerName); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: r}, to)
	return nil
}

func resultReconnectMcpServer(response json.RawMessage) (json.RawMessage, error) { return nil, nil }

func callSetMcpPermissionModeOverride(s *State, ref string, args []json.RawMessage, to Effects) error {
	var r SetMcpPermissionModeOverrideRequest
	if err := methodArgs("setMcpPermissionModeOverride", args, &r.ServerName, &r.Mode); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: r}, to)
	return nil
}

// resultSetMcpPermissionModeOverride is the answer, or {} when the CLI answers with no body (mcp/server-methods).
func resultSetMcpPermissionModeOverride(response json.RawMessage) (json.RawMessage, error) {
	if len(response) == 0 || string(response) == "null" {
		return json.RawMessage("{}"), nil
	}
	return response, nil
}

func callSetMcpServers(s *State, ref string, args []json.RawMessage, to Effects) error {
	var r McpSetServersRequest
	if err := methodArgs("setMcpServers", args, &r.Servers); err != nil {
		return err
	}
	if r.Servers == nil {
		r.Servers = Record[McpServerConfig]{}
	}
	for _, f := range r.Servers {
		if f.Value.InProcess() && !slices.Contains(s.d.Mcp.SdkServers, f.Key) {
			s.d.Mcp.SdkServers = append(s.d.Mcp.SdkServers, f.Key)
			s.touch()
		}
	}
	s.call(Call{Ref: ref, Request: r}, to)
	return nil
}

func resultSetMcpServers(response json.RawMessage) (json.RawMessage, error) { return response, nil }

func callToggleMcpServer(s *State, ref string, args []json.RawMessage, to Effects) error {
	var r McpToggleRequest
	if err := methodArgs("toggleMcpServer", args, &r.ServerName, &r.Enabled); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: r}, to)
	return nil
}

func resultToggleMcpServer(response json.RawMessage) (json.RawMessage, error) { return nil, nil }
