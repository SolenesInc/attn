package claudesdk

import (
	"encoding/json"
	"fmt"
)

func onSystemElicitationComplete(s *State, m Message, to Effects) { s.yield(m, to) }

// ElicitationCompleteMessage is SDKElicitationCompleteMessage: the MCP server confirmed the URL elicitation
// ElicitationID was completed.
type ElicitationCompleteMessage struct {
	McpServerName string `json:"mcp_server_name"`
	ElicitationID string `json:"elicitation_id"`
	UUID          string `json:"uuid"`
	SessionID     string `json:"session_id"`
}

func (m Message) ElicitationComplete() (ElicitationCompleteMessage, error) {
	var v ElicitationCompleteMessage
	if m.Kind() != "system/elicitation_complete" {
		return v, fmt.Errorf("claudesdk: a %q message is not system/elicitation_complete", m.Kind())
	}
	if err := json.Unmarshal(m.Raw, &v); err != nil {
		return v, fmt.Errorf("claudesdk: read system/elicitation_complete: %w", err)
	}
	return v, nil
}
