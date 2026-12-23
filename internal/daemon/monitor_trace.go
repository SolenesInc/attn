package daemon

import (
	"context"
	"encoding/json"
	"net"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/statetrace"
)

func (d *Daemon) recordStateObservation(sessionID protocol.SessionID, obs statetrace.Observation) {
	if protocol.TrimID(sessionID) == "" {
		return
	}
	if monitor := d.sessionMonitor(sessionID); monitor != nil {
		monitor.Trace(obs)
		return
	}
	obs = sessionmonitor.Stamped(obs, d.clock.Wall())
	d.logf("%s", obs.LogLine(sessionID))
}

func (d *Daemon) traceStateVeto(sessionID protocol.SessionID, origin sessionmonitor.Origin, claim, reason string) {
	d.recordStateObservation(sessionID, statetrace.Observation{
		Source:     origin.Source,
		Claim:      claim,
		Detail:     origin.Detail,
		Outcome:    statetrace.OutcomeVetoed,
		Reason:     reason,
		ObservedAt: origin.ObservedAt,
	})
}

func (d *Daemon) traceStateEvidence(sessionID protocol.SessionID, origin sessionmonitor.Origin, claim string) {
	d.recordStateObservation(sessionID, statetrace.Observation{
		Source:     origin.Source,
		Claim:      claim,
		Detail:     origin.Detail,
		Outcome:    statetrace.OutcomeObserved,
		ObservedAt: origin.ObservedAt,
	})
}

func (d *Daemon) runStateExplain(ctx context.Context, c command.Caller, a command.StateExplainArgs) (any, error) {
	notFound := command.Refuse(command.CodeSessionNotFound, "no session %q; pass a name, short id, full id or unique prefix", a.ID)
	session, err := d.resolveLiveTargetSession(a.ID, c.Profile)
	if err != nil {
		return nil, sessionRefusal(a.ID, err, notFound)
	}
	if !c.Sees(session.ProfileID) {
		return nil, notFound
	}
	return d.stateExplainResult(ctx, session)
}

func (d *Daemon) stateExplainResult(ctx context.Context, session *protocol.Session) (*protocol.StateExplainResult, error) {
	answer, err := Call[protocol.MonitorStateTraceResult](ctx, d.router(), protocol.MonitorStateTraceMessage{Cmd: protocol.CmdMonitorStateTrace, SessionID: session.ID})
	var recorded []statetrace.Observation
	if err == nil {
		err = json.Unmarshal([]byte(answer.Observations), &recorded)
	}
	if err != nil {
		return nil, err
	}
	observations := make([]protocol.StateExplainEntry, 0, len(recorded))
	for _, obs := range recorded {
		entry := protocol.StateExplainEntry{
			Source:     obs.Source,
			Claim:      obs.Claim,
			Outcome:    string(obs.Outcome),
			ObservedAt: obs.ObservedAt.Format(time.RFC3339Nano),
			RecordedAt: obs.RecordedAt.Format(time.RFC3339Nano),
		}
		if obs.Detail != "" {
			entry.Detail = protocol.Ptr(obs.Detail)
		}
		if obs.Cause != "" {
			entry.Cause = protocol.Ptr(obs.Cause)
		}
		if obs.Reason != "" {
			entry.Reason = protocol.Ptr(obs.Reason)
		}
		if obs.Repeats > 0 {
			entry.Repeats = protocol.Ptr(obs.Repeats)
		}
		observations = append(observations, entry)
	}
	view, hasView := d.sessionRuntimeView(session.ID)
	state := session.State
	stateSince := strings.TrimSpace(session.StateSince)
	lastModelRequestAt := strings.TrimSpace(protocol.Deref(session.LastModelRequestAt))
	if hasView {
		state = view.State.V.State
		if !view.State.V.Since.IsZero() {
			stateSince = string(protocol.NewTimestamp(view.State.V.Since))
		}
		if !view.LastModelRequestAt.V.IsZero() {
			lastModelRequestAt = string(protocol.NewTimestamp(view.LastModelRequestAt.V))
		}
	}
	result := &protocol.StateExplainResult{
		SessionID:    session.ID,
		Agent:        session.Agent,
		State:        string(state),
		Observations: observations,
		Capacity:     statetrace.DefaultCapacity,
	}
	if stateSince != "" {
		result.StateSince = protocol.Ptr(stateSince)
	}
	if lastModelRequestAt != "" {
		result.LastModelRequestAt = protocol.Ptr(lastModelRequestAt)
	}
	result.Facts = d.attentionFacts(ctx, session, view, hasView, d.clock.Wall())
	result.Verdict = d.latestAttentionVerdict(session.ID)
	return result, nil
}

func (d *Daemon) handleHookNotification(conn net.Conn, msg *protocol.HookNotificationMessage) {
	sessionID := d.sessionInTerminal(msg.ID)
	if msg.Turn == "" {
		d.sendError(conn, "missing turn")
		return
	}
	detail := strings.TrimSpace(protocol.Deref(msg.Detail))
	d.traceStateEvidence(sessionID, sessionmonitor.Origin{Source: sessionmonitor.StateSourceHookNotify, Detail: detail}, string(msg.Turn))
	d.events().Turn(harness.FromTerminal(msg.ID), d.clock.Wall(), notificationTurn(msg.Turn, detail))
	d.sendOK(conn)
}

func (d *Daemon) handleHookStopFailure(conn net.Conn, msg *protocol.HookStopFailureMessage) {
	sessionID := d.sessionInTerminal(msg.ID)
	errorType := strings.TrimSpace(msg.ErrorType)
	if errorType == "" {
		d.sendError(conn, "missing error_type")
		return
	}
	message := strings.TrimSpace(protocol.Deref(msg.ErrorMessage))
	d.traceStateEvidence(sessionID, sessionmonitor.Origin{Source: sessionmonitor.StateSourceHookStopFailure, Detail: message}, errorType)
	d.events().Turn(harness.FromTerminal(msg.ID), d.clock.Wall(), harness.TurnEvent{Turn: harness.TurnFailed, Detail: stopFailureDetail(errorType, message)})
	d.sendOK(conn)
}

func (d *Daemon) handleHookCompaction(conn net.Conn, msg *protocol.HookCompactionMessage) {
	sessionID := d.sessionInTerminal(msg.ID)
	phase := "finished"
	if msg.Active {
		phase = "started"
	}
	trigger := strings.TrimSpace(protocol.Deref(msg.Trigger))
	d.traceStateEvidence(sessionID, sessionmonitor.Origin{Source: sessionmonitor.StateSourceHookCompaction, Detail: trigger}, phase)
	d.events().Compacting(harness.FromTerminal(msg.ID), msg.Active, trigger)
	d.sendOK(conn)
}

func notificationTurn(turn protocol.HookTurn, detail string) harness.TurnEvent {
	switch turn {
	case protocol.HookTurnApproval:
		return harness.TurnEvent{Turn: harness.TurnApproval, Detail: detail}
	case protocol.HookTurnPromptIdle:
		return harness.TurnEvent{Turn: harness.TurnPromptIdle}
	}
	return harness.TurnEvent{Turn: harness.TurnUnknown}
}

func (d *Daemon) tracePermissionMode(sessionID protocol.SessionID, mode string) {
	mode = strings.TrimSpace(mode)
	if mode == "" {
		return
	}
	d.traceStateEvidence(sessionID, sessionmonitor.Origin{Source: sessionmonitor.StateSourcePermissionMode}, mode)
}

func stopFailureDetail(errorType, message string) string {
	detail := strings.TrimSpace(errorType)
	if message = strings.TrimSpace(message); message != "" {
		detail += ": " + message
	}
	return detail
}

func (d *Daemon) registerHookCommands(commands *commandRegistry) {
	onSocket(commands, protocol.CmdState, servedInRecovery, d.handleState)
	onSocket(commands, protocol.CmdHookNotification, servedInRecovery, d.handleHookNotification)
	onSocket(commands, protocol.CmdHookStopFailure, servedInRecovery, d.handleHookStopFailure)
	onSocket(commands, protocol.CmdHookCompaction, servedInRecovery, d.handleHookCompaction)
	onSocketCall(commands, protocol.CmdSetSessionResumeID, servedInRecovery, d.handleObserveAgentConversation)
	onSocket(commands, protocol.CmdStop, servedInRecovery, d.handleStop)
	onSocket(commands, protocol.CmdFilesEdited, servedInRecovery, d.handleFilesEdited)
	onSocket(commands, protocol.CmdBackgroundTaskStarted, servedInRecovery, d.handleBackgroundTaskStarted)
}
