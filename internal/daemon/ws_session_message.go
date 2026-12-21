package daemon

import (
	"context"
	"encoding/json"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

const (
	annotatableMessageMaxChars = 64 * 1024
	annotatableWindowMessages  = 32
	annotatableWindowMaxChars  = 256 * 1024
)

func (d *Daemon) handleSessionMessagesGet(client *wsClient, msg *protocol.SessionMessagesGetMessage) {
	sessionID := protocol.TrimID(msg.SessionID)
	result := protocol.SessionMessagesGetResultMessage{
		Event:     protocol.EventSessionMessagesGetResult,
		RequestID: msg.RequestID,
		SessionID: sessionID,
		Messages:  []protocol.SessionMessage{},
		Status:    protocol.SessionMessageWindowStatusUnavailable,
	}
	if sessionID == "" {
		result.Error = protocol.Ptr("session_messages_get: session_id is required")
		d.sendToClient(client, result)
		return
	}

	session := d.clientStore(client).GetSession(sessionID)
	if session == nil {
		result.Error = protocol.Ptr("session_messages_get: unknown session " + string(sessionID))
		d.sendToClient(client, result)
		return
	}

	answer, err := Call[protocol.MonitorAssistantWindowResult](context.Background(), d.router(), protocol.MonitorAssistantWindowMessage{Cmd: protocol.CmdMonitorAssistantWindow, SessionID: sessionID})
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	var snapshot sessionmonitor.AssistantWindow
	if err := json.Unmarshal([]byte(answer.Window), &snapshot); err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	ok := answer.Available
	if !ok {
		detail := "live transcript watching is unavailable for this session"
		result.Success = true
		result.Detail = protocol.Ptr(detail)
		d.logf("session_messages_get: %s: %s (agent=%s dir=%s)", sessionID, detail, session.Agent, session.Directory)
		d.sendToClient(client, result)
		return
	}
	result.Success = true
	result.Status = snapshot.Status
	if snapshot.Detail != "" {
		result.Detail = protocol.Ptr(snapshot.Detail)
	}
	if snapshot.Report.DroppedOversize > 0 {
		d.logf("session_messages_get: %s: dropped %d message(s) over the %d-char per-message cap (largest %d chars); annotations cannot address a partial message",
			sessionID, snapshot.Report.DroppedOversize, annotatableMessageMaxChars, snapshot.Report.LargestDropped)
	}
	if snapshot.Report.DroppedOld > 0 {
		d.logf("session_messages_get: %s: window held %d of %d message(s); caps are %d messages / %d chars",
			sessionID, len(snapshot.Messages), len(snapshot.Messages)+snapshot.Report.DroppedOld, annotatableWindowMessages, annotatableWindowMaxChars)
	}
	if snapshot.Report.OmittedPrefix {
		d.logf("session_messages_get: %s: annotatable window began at the bounded transcript tail", sessionID)
	}

	for _, message := range snapshot.Messages {
		result.Messages = append(result.Messages, protocol.SessionMessage{
			Key:      message.Key,
			Markdown: message.Content,
		})
	}
	result.Truncated = snapshot.Report.Truncated()
	d.sendToClient(client, result)
}
