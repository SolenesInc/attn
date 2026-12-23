package daemon

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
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
	onApp(commands, protocol.CmdSessionAnnotationsGet, holdsClient, servedInRecovery, d.handleSessionAnnotationsGet)
	onApp(commands, protocol.CmdSessionAnnotationsSave, holdsClient, servedInRecovery, d.handleSessionAnnotationsSave)
	onApp(commands, protocol.CmdSessionAnnotationsClear, holdsClient, servedInRecovery, d.handleSessionAnnotationsClear)
	onApp(commands, protocol.CmdMarkdownAnnotationsGet, holdsClient, refusedInRecovery, d.handleMarkdownAnnotationsGet)
	onApp(commands, protocol.CmdMarkdownAnnotationsSave, holdsClient, refusedInRecovery, d.handleMarkdownAnnotationsSave)
}

func (d *Daemon) handleSessionAnnotationsGet(client *wsClient, msg *protocol.SessionAnnotationsGetMessage) {
	handler := newAnnotationDraftHandler(d, client, sessionAnnotationDraftAccessors(d.store), "session_id",
		func(result annotationDraftResult[protocol.SessionAnnotation]) protocol.SessionAnnotationsGetResultMessage {
			return protocol.SessionAnnotationsGetResultMessage{
				Event:       protocol.EventSessionAnnotationsGetResult,
				RequestID:   msg.RequestID,
				SessionID:   protocol.SessionID(result.key),
				Annotations: result.annotations,
				Note:        result.note,
				Generation:  result.generation,
				Success:     result.success,
				Error:       result.err,
			}
		})
	handler.get("session_annotations_get", string(msg.SessionID), decodeSessionAnnotations)
}

func (d *Daemon) handleSessionAnnotationsSave(client *wsClient, msg *protocol.SessionAnnotationsSaveMessage) {
	annotations := msg.Annotations
	if annotations == nil {
		annotations = []protocol.SessionAnnotation{}
	}
	handler := newAnnotationDraftHandler(d, client, sessionAnnotationDraftAccessors(d.store), "session_id",
		func(result annotationDraftResult[protocol.SessionAnnotation]) protocol.SessionAnnotationsSaveResultMessage {
			return protocol.SessionAnnotationsSaveResultMessage{
				Event:      protocol.EventSessionAnnotationsSaveResult,
				RequestID:  msg.RequestID,
				SessionID:  protocol.SessionID(result.key),
				Generation: result.generation,
				Success:    result.success,
				Stale:      result.stale,
				Error:      result.err,
			}
		})
	handler.save("session_annotations_save", string(msg.SessionID), annotations, protocol.Deref(msg.Note), msg.Generation)
}

func (d *Daemon) handleSessionAnnotationsClear(client *wsClient, msg *protocol.SessionAnnotationsClearMessage) {
	handler := newAnnotationDraftHandler(d, client, sessionAnnotationDraftAccessors(d.store), "session_id",
		func(result annotationDraftResult[protocol.SessionAnnotation]) protocol.SessionAnnotationsClearResultMessage {
			return protocol.SessionAnnotationsClearResultMessage{
				Event:      protocol.EventSessionAnnotationsClearResult,
				RequestID:  msg.RequestID,
				SessionID:  protocol.SessionID(result.key),
				Generation: result.generation,
				Success:    result.success,
				Error:      result.err,
			}
		})
	handler.clear("session_annotations_clear", string(msg.SessionID), msg.Generation)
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

func decodeSessionAnnotations(raw string) ([]protocol.SessionAnnotation, error) {
	if strings.TrimSpace(raw) == "" {
		return []protocol.SessionAnnotation{}, nil
	}
	var annotations []protocol.SessionAnnotation
	if err := json.Unmarshal([]byte(raw), &annotations); err != nil {
		return nil, err
	}
	if annotations == nil {
		annotations = []protocol.SessionAnnotation{}
	}
	return annotations, nil
}
