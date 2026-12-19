package claudesdk

import (
	"context"
	"encoding/json"
)

type mcpState struct{}

// OnElicitation answers an MCP server's request for user input. Its input is {request: ElicitationRequest} and it
// returns an ElicitationResult, such as {"action": "accept", "content": {...}}.
type OnElicitation func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)

// OnUserDialog answers a dialog the CLI asks the host to show. Its input is {request: UserDialogRequest} and it
// returns a UserDialogResult, {"behavior": "completed", "result": ...} or {"behavior": "cancelled"}.
type OnUserDialog func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)

// ElicitationControlRequest is the CLI's elicitation request: an MCP server asks the user for input.
type ElicitationControlRequest struct {
	McpServerName   string          `json:"mcp_server_name"`
	Message         string          `json:"message"`
	Mode            Opt[string]     `json:"mode,omitzero"`
	URL             Opt[string]     `json:"url,omitzero"`
	ElicitationID   Opt[string]     `json:"elicitation_id,omitzero"`
	RequestedSchema json.RawMessage `json:"requested_schema,omitzero"`
	PropertyOrder   Opt[[]string]   `json:"property_order,omitzero"`
	Title           Opt[string]     `json:"title,omitzero"`
	DisplayName     Opt[string]     `json:"display_name,omitzero"`
	Description     Opt[string]     `json:"description,omitzero"`
}

// ElicitationRequest is the request onElicitation receives, under its TypeScript names.
type ElicitationRequest struct {
	ServerName      string          `json:"serverName"`
	Message         string          `json:"message"`
	Mode            Opt[string]     `json:"mode,omitzero"`
	URL             Opt[string]     `json:"url,omitzero"`
	ElicitationID   Opt[string]     `json:"elicitationId,omitzero"`
	RequestedSchema json.RawMessage `json:"requestedSchema,omitzero"`
	Title           Opt[string]     `json:"title,omitzero"`
	DisplayName     Opt[string]     `json:"displayName,omitzero"`
	Description     Opt[string]     `json:"description,omitzero"`
}

// ElicitationDecline is what the SDK answers an elicitation with when the caller gave no onElicitation
// (mcp/elicitation-no-handler).
var ElicitationDecline = json.RawMessage(`{"action":"decline"}`)

func decodeElicitation(request json.RawMessage) (InboundRequest, error) {
	var r ElicitationControlRequest
	err := json.Unmarshal(request, &r)
	return r, err
}

func (ElicitationControlRequest) Subtype() string  { return "elicitation" }
func (ElicitationControlRequest) Callback() string { return "onElicitation" }

func (r ElicitationControlRequest) Input() json.RawMessage {
	return callbackInput(ElicitationRequest{
		ServerName: r.McpServerName, Message: r.Message, Mode: r.Mode, URL: r.URL, ElicitationID: r.ElicitationID,
		RequestedSchema: r.RequestedSchema, Title: r.Title, DisplayName: r.DisplayName, Description: r.Description,
	})
}

func (ElicitationControlRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return answer, nil
}

func decodeMcpMessage(request json.RawMessage) (InboundRequest, error) { return nil, ErrNotPorted }

// UserDialogControlRequest is the CLI's request_user_dialog: a tool asks the host to show a blocking dialog.
type UserDialogControlRequest struct {
	DialogKind string          `json:"dialog_kind"`
	Payload    json.RawMessage `json:"payload,omitzero"`
	ToolUseID  Opt[string]     `json:"tool_use_id,omitzero"`
}

// UserDialogRequest is the request onUserDialog receives, under its TypeScript names.
type UserDialogRequest struct {
	DialogKind string          `json:"dialogKind"`
	Payload    json.RawMessage `json:"payload,omitzero"`
	ToolUseID  Opt[string]     `json:"toolUseID,omitzero"`
}

func decodeRequestUserDialog(request json.RawMessage) (InboundRequest, error) {
	var r UserDialogControlRequest
	err := json.Unmarshal(request, &r)
	return r, err
}

func (UserDialogControlRequest) Subtype() string  { return "request_user_dialog" }
func (UserDialogControlRequest) Callback() string { return "onUserDialog" }

func (r UserDialogControlRequest) Input() json.RawMessage {
	return callbackInput(UserDialogRequest(r))
}

func (UserDialogControlRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return answer, nil
}

// callbackInput is a callback's arguments: the request, under its TypeScript names.
func callbackInput(request any) json.RawMessage {
	b, _ := json.Marshal(struct {
		Request any `json:"request"`
	}{request})
	return b
}
