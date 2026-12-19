package claudesdk

import (
	"context"
	"encoding/json"
	"slices"
)

type mcpState struct {
	SentServers bool     `json:"sent_servers,omitzero"`
	SdkServers  []string `json:"sdk_servers,omitzero"`
	Elicits     bool     `json:"elicits,omitzero"`
	Dialogs     bool     `json:"dialogs,omitzero"`
}

func newMcpState(o *Options) mcpState {
	_, sent := initMcpServers(o)
	m := mcpState{SentServers: sent, Elicits: o.OnElicitation != nil, Dialogs: o.OnUserDialog != nil}
	servers, _ := o.McpServers.Get()
	for _, f := range servers {
		if f.Value.InProcess() {
			m.SdkServers = append(m.SdkServers, f.Key)
		}
	}
	return m
}

type OnElicitation func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)

type OnUserDialog func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)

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
	requestID       string
}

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

var ElicitationDecline = json.RawMessage(`{"action":"decline"}`)

func decodeElicitation(id string, request json.RawMessage) (InboundRequest, error) {
	var r ElicitationControlRequest
	err := json.Unmarshal(request, &r)
	r.requestID = id
	return r, err
}

func (ElicitationControlRequest) answerAlone(s *State) (Answer, bool) {
	return Answer{Result: ElicitationDecline}, !s.d.Mcp.Elicits
}

func (ElicitationControlRequest) Subtype() string  { return "elicitation" }
func (ElicitationControlRequest) Callback() string { return "onElicitation" }

func (r ElicitationControlRequest) Input() json.RawMessage {
	return callbackInput(r.requestID, ElicitationRequest{
		ServerName: r.McpServerName, Message: r.Message, Mode: r.Mode, URL: r.URL, ElicitationID: r.ElicitationID,
		RequestedSchema: r.RequestedSchema, Title: r.Title, DisplayName: r.DisplayName, Description: r.Description,
	})
}

func (ElicitationControlRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return answer, nil
}

type McpMessageRequest struct {
	ServerName string          `json:"server_name"`
	Message    json.RawMessage `json:"message"`
}

func decodeMcpMessage(_ string, request json.RawMessage) (InboundRequest, error) {
	var r McpMessageRequest
	err := json.Unmarshal(request, &r)
	return r, err
}

func (McpMessageRequest) Subtype() string  { return "mcp_message" }
func (McpMessageRequest) Callback() string { return "mcpMessage" }

func (r McpMessageRequest) Input() json.RawMessage {
	b, _ := json.Marshal(struct {
		ServerName string          `json:"serverName"`
		Message    json.RawMessage `json:"message"`
	}{r.ServerName, r.Message})
	return b
}

func (McpMessageRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return json.Marshal(struct {
		McpResponse json.RawMessage `json:"mcp_response"`
	}{answer})
}

func (r McpMessageRequest) answerAlone(s *State) (Answer, bool) {
	if slices.Contains(s.d.Mcp.SdkServers, r.ServerName) {
		return Answer{}, false
	}
	return Answer{Err: "SDK MCP server not found: " + r.ServerName}, true
}

type UserDialogControlRequest struct {
	DialogKind string          `json:"dialog_kind"`
	Payload    json.RawMessage `json:"payload,omitzero"`
	ToolUseID  Opt[string]     `json:"tool_use_id,omitzero"`
	requestID  string
}

type UserDialogRequest struct {
	DialogKind string          `json:"dialogKind"`
	Payload    json.RawMessage `json:"payload,omitzero"`
	ToolUseID  Opt[string]     `json:"toolUseID,omitzero"`
}

func decodeRequestUserDialog(id string, request json.RawMessage) (InboundRequest, error) {
	var r UserDialogControlRequest
	err := json.Unmarshal(request, &r)
	r.requestID = id
	return r, err
}

func (UserDialogControlRequest) answerAlone(s *State) (Answer, bool) {
	return Answer{Silent: true}, !s.d.Mcp.Dialogs
}

func (UserDialogControlRequest) Subtype() string  { return "request_user_dialog" }
func (UserDialogControlRequest) Callback() string { return "onUserDialog" }

func (r UserDialogControlRequest) Input() json.RawMessage {
	return callbackInput(r.requestID, UserDialogRequest{DialogKind: r.DialogKind, Payload: r.Payload, ToolUseID: r.ToolUseID})
}

func (UserDialogControlRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return answer, nil
}

func callbackInput(requestID string, request any) json.RawMessage {
	type options struct {
		RequestID string `json:"requestId"`
	}
	b, _ := json.Marshal(struct {
		Request any     `json:"request"`
		Options options `json:"options"`
	}{request, options{requestID}})
	return b
}
