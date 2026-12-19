package claudesdk

import "encoding/json"

type McpReadResourceRequest struct{}

func (McpReadResourceRequest) Subtype() string { return "mcp_read_resource" }

type McpReconnectRequest struct{}

func (McpReconnectRequest) Subtype() string { return "mcp_reconnect" }

type McpSetServersRequest struct{}

func (McpSetServersRequest) Subtype() string { return "mcp_set_servers" }

type McpStatusRequest struct{}

func (McpStatusRequest) Subtype() string { return "mcp_status" }

type McpToggleRequest struct{}

func (McpToggleRequest) Subtype() string { return "mcp_toggle" }

type SetMcpPermissionModeOverrideRequest struct{}

func (SetMcpPermissionModeOverrideRequest) Subtype() string {
	return "set_mcp_permission_mode_override"
}

func callMcpServerStatus(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultMcpServerStatus(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callReadMcpResource(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReadMcpResource(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callReconnectMcpServer(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReconnectMcpServer(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callSetMcpPermissionModeOverride(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSetMcpPermissionModeOverride(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callSetMcpServers(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSetMcpServers(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callToggleMcpServer(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultToggleMcpServer(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}
