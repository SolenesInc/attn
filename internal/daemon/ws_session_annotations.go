package daemon

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

const (
	annotationSubmitStatusDelivered = "delivered"
	annotationSubmitStatusNoted     = "noted"
	annotationSubmitStatusSkipped   = "skipped_pending_approval"
	annotationSubmitStatusError     = "error"
)

func (d *Daemon) registerAnnotationCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdSessionAnnotationsSubmit, func(_ *wsClient, msg *protocol.SessionAnnotationsSubmitMessage) way {
		return besideClientInOrder(d.sessionOrder(protocol.TrimID(msg.SessionID)))
	}, refusedInRecovery, d.handleSessionAnnotationsSubmit)
	onApp(commands, protocol.CmdMarkdownAnnotationsSubmit, func(client *wsClient, msg *protocol.MarkdownAnnotationsSubmitMessage) way {
		if target := protocol.TrimID(protocol.SessionID(protocol.Deref(msg.TargetSessionID))); target != "" {
			return besideClientInOrder(d.sessionOrder(target))
		}
		return holdsClient(client, msg)
	}, refusedInRecovery, d.handleMarkdownAnnotationsSubmit)
	onApp(commands, protocol.CmdMarkdownAnnotationsGet, holdsClient, refusedInRecovery, d.handleMarkdownAnnotationsGet)
	onApp(commands, protocol.CmdMarkdownAnnotationsSave, holdsClient, refusedInRecovery, d.handleMarkdownAnnotationsSave)
}

func (d *Daemon) handleSessionAnnotationsSubmit(client *wsClient, msg *protocol.SessionAnnotationsSubmitMessage) {
	sessionID := protocol.TrimID(msg.SessionID)
	result := protocol.SessionAnnotationsSubmitResultMessage{
		Event:     protocol.EventSessionAnnotationsSubmitResult,
		RequestID: msg.RequestID,
		SessionID: sessionID,
		Status:    annotationSubmitStatusError,
	}
	fail := func(errText string) {
		result.Error = protocol.Ptr(errText)
		d.sendToClient(client, result)
	}
	if sessionID == "" {
		fail("session_annotations_submit: session_id is required")
		return
	}
	if strings.TrimSpace(msg.Text) == "" {
		fail("session_annotations_submit: text is required")
		return
	}
	if d.clientStore(client).GetSession(sessionID) == nil {
		fail(string("session_annotations_submit: unknown session " + sessionID))
		return
	}
	delivery := sessionmonitor.ComposedInput(msg.RequestID, msg.Text)
	attempt := d.placeDelivery(context.Background(), sessionID, delivery)
	if attempt.Stage != sessionmonitor.Placed {
		if sessionmonitor.DeferredError(attempt.Err) {
			result.Status = annotationSubmitStatusSkipped
			d.sendToClient(client, result)
			return
		}
		d.logf("session_annotations_submit: %s: delivery failed: %v", sessionID, attempt.Err)
		fail(attempt.Err.Error())
		return
	}
	result.Success = true
	result.Status = annotationSubmitStatusDelivered
	d.sendToClient(client, result)
}
