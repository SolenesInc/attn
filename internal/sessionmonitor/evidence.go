package sessionmonitor

import (
	"strings"
	"time"

	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/statetrace"
)

func (m *Monitor) Evidence() (Evidence, bool) {
	if m == nil {
		return Evidence{}, false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	m.watch.mu.Lock()
	defer m.watch.mu.Unlock()
	return Evidence{m.watch.terminal, m.evidence}, true
}

func movedAt(at time.Time, mutate func(*Evidence)) func(*Evidence) {
	return func(e *Evidence) {
		mutate(e)
		e.LastMovement = at
	}
}

func (m *Monitor) RecordEvidence(at time.Time, mutate func(*Evidence)) bool {
	if m == nil {
		return false
	}
	return m.UpdateEvidence(nil, movedAt(at, mutate))
}

func (m *Monitor) UpdateEvidence(unchanged func(*Evidence) bool, mutate func(*Evidence)) bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	m.watch.mu.Lock()
	evidence := Evidence{m.watch.terminal, m.evidence}
	if unchanged != nil && unchanged(&evidence) {
		m.watch.mu.Unlock()
		m.mu.Unlock()
		return false
	}
	owed := evidence.InitialPromptOwed
	mutate(&evidence)
	m.watch.terminal, m.evidence = evidence.TerminalEvidence, evidence.ConversationEvidence
	m.watch.mu.Unlock()
	m.recordUnseenRunLocked(evidence, m.registry.host.Clock().Wall())
	m.resolveSoonLocked()
	promptTaken := owed && !evidence.InitialPromptOwed
	var view View
	if promptTaken {
		view = m.viewLocked()
	}
	m.mu.Unlock()
	if promptTaken {
		m.publish(view)
	}
	return true
}

func (m *Monitor) RecordPTY(obs pty.Observation) bool {
	if m == nil {
		return false
	}
	at := obs.At
	if at.IsZero() {
		at = m.registry.host.Clock().Wall()
	}
	mutate, ok := PTYEvidence(obs, at)
	if !ok {
		return false
	}
	if showsHarnessStarted(obs) {
		m.harnessStarted()
	}
	return m.UpdateEvidence(func(e *Evidence) bool {
		return holdsPTYEvidence(e, obs)
	}, movedAt(at, func(e *Evidence) {
		mutate(e)
		if e.Compacting && e.ProgramStatus != nil && e.ProgramStatus.Claim == sessionstate.ClaimSettled {
			m.endCompaction(e, at)
		}
	}))
}

func (m *Monitor) RecordServerStatus(status string, at time.Time) bool {
	if m == nil {
		return false
	}
	obs := pty.Observation{Source: pty.SourceProgramStatus, Claim: status, At: at}
	return m.UpdateEvidence(func(e *Evidence) bool {
		return holdsProgramStatus(e, obs, sessionstate.SourceAppServer)
	}, movedAt(at, programStatusEvidence(obs, at, sessionstate.SourceAppServer)))
}

func PTYEvidence(obs pty.Observation, at time.Time) (func(*Evidence), bool) {
	mutate, ok := terminalEvidence(obs, at)
	if !ok {
		return nil, false
	}
	return func(e *Evidence) {
		if reportedByServer(e) {
			e.ClearProgramStatus()
		}
		mutate(e)
	}, true
}

func terminalEvidence(obs pty.Observation, at time.Time) (func(*Evidence), bool) {
	if obs.Source == pty.SourceProgramStatus {
		return programStatusEvidence(obs, at, sessionstate.SourceProgramStatus), true
	}
	return heartbeatEvidence(obs, at)
}

func holdsPTYEvidence(e *Evidence, obs pty.Observation) bool {
	if reportedByServer(e) {
		return false
	}
	if obs.Source == pty.SourceProgramStatus {
		return holdsProgramStatus(e, obs, sessionstate.SourceProgramStatus)
	}
	return e.ProgramStatus != nil || holdsSettledHeartbeat(e, obs)
}

func readBeforeVerdict(e *Evidence, at time.Time) bool {
	return e.LastClassifier != nil && !at.After(e.LastClassifier.ObservedAt)
}

func reportedByServer(e *Evidence) bool {
	return e.ProgramStatus != nil && e.ProgramStatus.Source == sessionstate.SourceAppServer
}

func ProgramStatusClaim(claim string) (sessionstate.Claim, bool) {
	switch claim {
	case pty.ProgramWorking:
		return sessionstate.ClaimBusy, true
	case pty.ProgramBlockedPermission:
		return sessionstate.ClaimApprovalPending, true
	case pty.ProgramBlocked, pty.ProgramBlockedQuestion, pty.ProgramBlockedAuth:
		return sessionstate.ClaimNeedsInput, true
	case pty.ProgramError:
		return sessionstate.ClaimStopFailed, true
	case pty.ProgramDone, pty.ProgramIdle:
		return sessionstate.ClaimSettled, true
	default:
		return "", false
	}
}

func holdsProgramStatus(e *Evidence, obs pty.Observation, source sessionstate.Source) bool {
	claim, reported := ProgramStatusClaim(obs.Claim)
	if !reported {
		return e.ProgramStatus == nil
	}
	if e.ProgramStatus == nil ||
		e.ProgramStatus.Source != source ||
		e.ProgramStatus.Claim != claim ||
		e.ProgramStatus.Detail != obs.Detail {
		return false
	}
	return e.LastHarnessEvent == nil || !e.LastHarnessEvent.ObservedAt.After(e.ProgramStatus.ObservedAt)
}

func programStatusEvidence(obs pty.Observation, at time.Time, source sessionstate.Source) func(*Evidence) {
	claim, reported := ProgramStatusClaim(obs.Claim)
	status := sessionstate.Observation{Source: source, Claim: claim, Detail: obs.Detail, ObservedAt: at}
	return func(e *Evidence) {
		if claim == sessionstate.ClaimBusy && !sessionstate.TellsOfBackgroundWork(status, e.ConversationEvidence) {
			e.LastBusyAt = at
			if readBeforeVerdict(e, at) {
				return
			}
		}
		e.Heartbeat = nil
		if !reported {
			e.ClearProgramStatus()
			return
		}
		e.ProgramStatus = &status
	}
}

func holdsSettledHeartbeat(e *Evidence, obs pty.Observation) bool {
	switch obs.Claim {
	case "approval", "unclassified", "busy":
		return false
	}
	return e.Heartbeat != nil &&
		e.Heartbeat.Claim == sessionstate.ClaimSettled &&
		e.Heartbeat.Detail == obs.Detail
}

func (m *Monitor) HoldsPTY(obs pty.Observation) bool {
	if m == nil {
		return false
	}
	evidence, ok := m.Evidence()
	return ok && holdsPTYEvidence(&evidence, obs)
}

func heartbeatEvidence(obs pty.Observation, at time.Time) (func(*Evidence), bool) {
	if obs.Source != pty.SourceHeartbeat {
		return nil, false
	}
	switch obs.Claim {
	case "approval":
		return func(e *Evidence) {
			e.LastHarnessEvent = &sessionstate.Observation{
				Source:     sessionstate.SourceHarnessEvent,
				Claim:      sessionstate.ClaimApprovalPending,
				Detail:     obs.Detail,
				ObservedAt: at,
			}
			e.Heartbeat = &sessionstate.Observation{
				Source:     sessionstate.SourceHeartbeat,
				Claim:      sessionstate.ClaimSettled,
				Detail:     obs.Detail,
				ObservedAt: at,
			}
		}, true
	case "unclassified":
		return func(*Evidence) {}, true
	}
	claim := sessionstate.ClaimSettled
	if obs.Claim == "busy" {
		claim = sessionstate.ClaimBusy
	}
	return func(e *Evidence) {
		if claim == sessionstate.ClaimBusy {
			e.LastBusyAt = at
			dropApprovalShownEarlierInTheSameRead(e, at)
			if readBeforeVerdict(e, at) {
				return
			}
		}
		e.Heartbeat = &sessionstate.Observation{
			Source:     sessionstate.SourceHeartbeat,
			Claim:      claim,
			Detail:     obs.Detail,
			ObservedAt: at,
		}
	}, true
}

func dropApprovalShownEarlierInTheSameRead(e *Evidence, read time.Time) {
	if e.LastHarnessEvent != nil && e.LastHarnessEvent.Claim == sessionstate.ClaimApprovalPending && e.LastHarnessEvent.ObservedAt.Equal(read) {
		e.LastHarnessEvent = nil
	}
}

func (m *Monitor) Restart(launch Launch, fresh Evidence) {
	if m == nil {
		return
	}
	m.Begin(launch)
	m.UpdateEvidence(nil, func(e *Evidence) { *e = fresh })
}

func (m *Monitor) Begin(launch Launch) {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.directory, m.branch, m.startedAt = launch.Directory, launch.Branch, launch.StartedAt
	m.state = StateView{Quiet: true, Sequence: m.state.Sequence + 1, State: launch.State, Since: launch.StateSince, Updated: launch.StateUpdated}
	m.followStateForOvertimeLocked()
	m.unseenRun = sessionstate.Resolution{}
	m.linkRests = false
	if !launch.LastModelRequestAt.IsZero() {
		m.lastModelRequestAt = launch.LastModelRequestAt
	}
	if launch.RunRecord.ID != "" {
		m.runRecord = launch.RunRecord
	}
	if !launch.LastSeen.IsZero() {
		m.touchedAt = launch.LastSeen
	}
	m.completions.restoreLocked(launch.ServerCompletion)
	if launch.Cost.Initialized {
		m.loadCostLocked(launch.Cost)
	}
	m.firstReportAt = time.Time{}
	m.reason = ""
	m.clearDwellLocked()
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
}

func (m *Monitor) HarnessStarting(agent string) {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.backgroundTasks, m.launches, m.backgroundReported = nil, nil, false
	if m.policy.Signals.TurnStarts != harness.TurnStartsReported {
		view := m.viewLocked()
		m.mu.Unlock()
		m.publish(view)
		return
	}
	m.awaitingHarness = true
	m.watchFolderTrustQuestionLocked(agent)
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
}

func (m *Monitor) harnessStarted() {
	m.mu.Lock()
	if !m.awaitingHarness {
		m.mu.Unlock()
		return
	}
	m.awaitingHarness = false
	m.stopFolderTrustReadLocked()
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
	m.clearFolderTrustQuestion()
}

func showsHarnessStarted(obs pty.Observation) bool {
	switch obs.Source {
	case pty.SourceHeartbeat:
		return obs.Claim != "unclassified"
	case pty.SourceProgramStatus:
		_, reported := ProgramStatusClaim(obs.Claim)
		return reported
	}
	return false
}

func (m *Monitor) RecordBracket(state string) {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	m.RecordEvidence(at, func(e *Evidence) {
		switch state {
		case protocol.StateWorking:
			if !e.TurnOpen {
				e.TurnSince = at
			}
			e.TurnOpen = true
			e.TurnEverOpened = true
			m.takeInitialPromptLocked(&e.ConversationEvidence)
			e.LastClassifier = nil
			if e.LastHarnessEvent != nil {
				switch e.LastHarnessEvent.Claim {
				case sessionstate.ClaimApprovalPending,
					sessionstate.ClaimNeedsInput,
					sessionstate.ClaimFolderTrust,
					sessionstate.ClaimStopFailed,
					sessionstate.ClaimTurnAborted:
					e.LastHarnessEvent = nil
				}
			}
			e.Compacting = false
			e.IdleCompaction = false
			e.BackgroundWork = false
			e.PendingCron = false
		case protocol.StateIdle:
			recordAgentStopped(e)
		case protocol.StateWaitingInput:
			recordAgentStopped(e)
			e.LastHarnessEvent = &sessionstate.Observation{
				Source:     sessionstate.SourceHarnessEvent,
				Claim:      sessionstate.ClaimNeedsInput,
				ObservedAt: at,
			}
		case protocol.StatePendingApproval:
			e.LastHarnessEvent = &sessionstate.Observation{
				Source:     sessionstate.SourceHarnessEvent,
				Claim:      sessionstate.ClaimApprovalPending,
				ObservedAt: at,
			}
		}
	})
}

func (m *Monitor) takeInitialPromptLocked(e *sessionstate.ConversationEvidence) {
	if e.InitialPromptOwed {
		m.input.launchPromptTakenLocked()
	}
	e.InitialPromptOwed = false
	m.owedInitialPrompt = ""
}

func recordAgentStopped(e *Evidence) {
	e.TurnOpen = false
	e.ToolOpen = false
	recordStop(e)
}

func recordStop(e *Evidence) {
	e.IdleCompaction = false
	e.BusyAtStop = e.LastBusyAt
}

func stoppedAtItsPrompt(e *Evidence) bool {
	return (!e.TurnOpen && !e.ToolOpen) || e.BackgroundWork || e.PendingCron
}

func (m *Monitor) RecordTurnAborted(detail string, abortedAt, observedAt time.Time) {
	if m == nil {
		return
	}
	if observedAt.IsZero() {
		observedAt = m.registry.host.Clock().Wall()
	}
	at := abortedAt
	if at.IsZero() {
		at = observedAt
	}
	m.UpdateEvidence(func(e *Evidence) bool { return at.Before(e.TurnSince) }, movedAt(observedAt, func(e *Evidence) {
		m.input.userSubmit = false
		m.judged.observeLocked(at)
		recordAgentStopped(e)
		e.LastHarnessEvent = &sessionstate.Observation{
			Source:     sessionstate.SourceHarnessEvent,
			Claim:      sessionstate.ClaimTurnAborted,
			Detail:     detail,
			ObservedAt: at,
		}
	}))
}

func (m *Monitor) RecordTurnEnded(classifies bool) {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	m.RecordEvidence(at, func(e *Evidence) {
		m.input.userSubmit = false
		recordAgentStopped(e)
		if classifies {
			e.ClassifyingSince = at
		} else {
			m.judged.observeLocked(at)
		}
	})
}

func classifierVerdictMutation(state string, observedAt time.Time) func(*Evidence) {
	claim := classifierClaim(state)
	if claim == "" {
		return nil
	}
	return func(e *Evidence) {
		e.LastClassifier = &sessionstate.Observation{
			Source:     sessionstate.SourceClassifier,
			Claim:      claim,
			ObservedAt: observedAt,
		}
	}
}

func (m *Monitor) RecordStopFacts(backgroundWork, pendingCron bool) {
	if m == nil {
		return
	}
	m.RecordEvidence(m.registry.host.Clock().Wall(), func(e *Evidence) {
		recordStop(e)
		e.BackgroundWork = backgroundWork
		e.PendingCron = pendingCron
	})
}

func (m *Monitor) RecordReviewer(inLoop bool) {
	if m == nil {
		return
	}
	m.RecordEvidence(m.registry.host.Clock().Wall(), func(e *Evidence) {
		e.ReviewerInLoop = inLoop
	})
}

const (
	compactionTriggerAuto = "auto"
)

func (m *Monitor) RecordApproval(detail string) {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	m.RecordEvidence(at, func(e *Evidence) {
		e.LastHarnessEvent = &sessionstate.Observation{
			Source:     sessionstate.SourceHarnessEvent,
			Claim:      sessionstate.ClaimApprovalPending,
			Detail:     detail,
			ObservedAt: at,
		}
	})
}

func (m *Monitor) RecordPromptIdle() {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	m.RecordEvidence(at, func(e *Evidence) {
		e.PromptIdleAt = at
	})
}

func (m *Monitor) RecordStopFailure(errorType string, message string) {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	detail := strings.TrimSpace(errorType)
	if message = strings.TrimSpace(message); message != "" {
		detail = detail + ": " + message
	}
	m.RecordEvidence(at, func(e *Evidence) {
		m.judged.observeLocked(at)
		e.LastHarnessEvent = &sessionstate.Observation{
			Source:     sessionstate.SourceHarnessEvent,
			Claim:      sessionstate.ClaimStopFailed,
			Detail:     detail,
			ObservedAt: at,
		}
	})
}

func (m *Monitor) RecordCompaction(active bool, trigger string) {
	if m == nil {
		return
	}
	if m.harnessReportsState() {
		m.recordLinkCompaction(active)
		return
	}
	now := m.registry.host.Clock().Wall()
	m.RecordEvidence(now, func(e *Evidence) {
		if active {
			e.Compacting = true
			e.IdleCompaction = trigger == compactionTriggerAuto && stoppedAtItsPrompt(e)
			return
		}
		m.endCompaction(e, now)
	})
}

// recordLinkCompaction shows a session whose harness owns its state working, for the reason compacting, while it
// compacts. A compaction during a run leaves the state to the run. One while no run is open opens no run and no turn,
// and puts the session back as it was once it ends, unless a run took the session over meanwhile.
func (m *Monitor) recordLinkCompaction(active bool) {
	m.mu.Lock()
	current := m.state.State
	m.linkRests = m.linkRests && (m.evidence.BackgroundWork || current == protocol.SessionStateWorking)
	var change *Change
	switch {
	case active && current != protocol.SessionStateWorking:
		m.compactedFrom = current
		change = &Change{State: protocol.StateWorking, Cause: LinkCompaction{}}
	case !active && m.compactedFrom != "" && current == protocol.SessionStateWorking && m.state.Cause == CauseName(LinkCompaction{}):
		change = &Change{State: string(m.compactedFrom), Cause: LinkCompaction{}}
	}
	if !active {
		m.compactedFrom = ""
	}
	if change != nil {
		m.mu.Unlock()
		m.applyStates([]Change{*change})
		return
	}
	m.reason = compactionReason(active)
	m.state.Reason = m.reason
	if !active && m.linkRests {
		m.resolveSoonLocked()
	}
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
}

func compactionReason(active bool) string {
	if active {
		return string(sessionstate.ReasonCompacting)
	}
	return ""
}

func (m *Monitor) compactionStateLocked(change Change) bool {
	m.reason = compactionReason(change.State == protocol.StateWorking)
	if !m.changeStateLocked(change.State, change.Cause, change.RequestStartedAt, m.registry.host.Clock().Wall()) {
		return false
	}
	m.state.Origin = change.Origin
	m.state.Cause = CauseName(change.Cause)
	return true
}

func (m *Monitor) endCompaction(e *Evidence, now time.Time) {
	e.Compacting = false
	if e.IdleCompaction {
		e.LastBusyAt = e.BusyAtStop
		e.IdleCompaction = !sessionstate.Parked(e.TerminalEvidence, e.ConversationEvidence, sessionstate.PolicyFor(m.policy.Signals), now)
	}
}

func (m *Monitor) RecordProcessExit() {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	m.RecordEvidence(at, func(e *Evidence) {
		e.Process = &sessionstate.Observation{
			Source:     sessionstate.SourceProcess,
			Claim:      sessionstate.ClaimExited,
			ObservedAt: at,
		}
	})
}

func (m *Monitor) RecordExitPublished(exit Exit) {
	if m == nil {
		return
	}
	at := m.registry.host.Clock().Wall()
	m.UpdateEvidence(func(*Evidence) bool { return !SameExit(m.exit, &exit) }, movedAt(at, func(e *Evidence) {
		e.Process = &sessionstate.Observation{
			Source:     sessionstate.SourceProcess,
			Claim:      sessionstate.ClaimExited,
			ObservedAt: at,
		}
	}))
}

func (m *Monitor) recordClassifierStarted(at time.Time) {
	m.RecordEvidence(at, func(e *Evidence) { e.ClassifyingSince = at })
	if m.current() {
		m.CancelAutoSettle("classification started")
	}
}

func (m *Monitor) concludeClassification(started time.Time, verdict func(*Evidence), judgedThrough time.Time) {
	if m.current() {
		m.SyncAutoSettle()
	}
	m.RecordEvidence(m.registry.host.Clock().Wall(), func(e *Evidence) {
		laterVerdict := e.LastClassifier != nil && e.LastClassifier.ObservedAt.After(started)
		if verdict != nil && !laterVerdict {
			verdict(e)
		}
		m.judged.observeLocked(judgedThrough)
		if laterStarted := e.ClassifyingSince.After(started); !laterStarted {
			e.ClassifyingSince = time.Time{}
		}
	})
}

var ResolverOwnedStates = map[protocol.SessionState]bool{
	protocol.SessionStateLaunching:       true,
	protocol.SessionStateWorking:         true,
	protocol.SessionStatePendingApproval: true,
	protocol.SessionStateWaitingInput:    true,
	protocol.SessionStateIdle:            true,
	protocol.SessionStateScheduled:       true,
	protocol.SessionStateUnknown:         true,
}

func (m *Monitor) publishResolution(current protocol.SessionState, unseenRun sessionstate.Resolution, resolution sessionstate.Resolution, completion int64, judgedThrough time.Time, dwell time.Duration, now time.Time) (resolverOwnsState bool) {
	linkOwns := m.linkOwnsState()
	resolverOwnsState = ResolverOwnedStates[current] && !linkOwns
	var replayed []Change
	if resolverOwnsState && unseenRun.State == protocol.SessionStateWorking && current != protocol.SessionStateWorking && resolution.State != protocol.SessionStateWorking {
		replayed = []Change{resolverChange(unseenRun, 0, time.Time{})}
	}
	if resolution.Hold {
		m.traceResolutionSkip(resolution, string(resolution.Reason))
		return resolverOwnsState
	}
	if resolution.Reason == sessionstate.ReasonNoEvidence {
		return resolverOwnsState
	}
	if linkOwns {
		m.forgetUnseenRun(unseenRun)
		m.traceResolutionSkip(resolution, "link_owns_state")
		return false
	}
	if len(replayed) == 0 && (!ResolverOwnedStates[current] || (resolution.State == current && !m.endsUnseenServerRun(completion))) {
		m.forgetUnseenRun(unseenRun)
		m.clearDwell()
		m.mu.Lock()
		reasoned := m.reason != string(resolution.Reason) && ResolverOwnedStates[current]
		m.reason = string(resolution.Reason)
		applied := m.completions.applyLocked(completion)
		judged := m.judged.applyLocked(judgedThrough)
		var view View
		if reasoned || applied || judged {
			view = m.viewLocked()
		}
		m.mu.Unlock()
		if reasoned || applied || judged {
			m.publish(view)
		}
		return resolverOwnsState
	}
	if !m.dwellReady(resolution.State, dwell) {
		m.traceResolutionSkip(resolution, "dwell")
		return true
	}
	m.forgetUnseenRun(unseenRun)
	m.applyStates(append(replayed, resolverChange(resolution, completion, judgedThrough)))
	return true
}

func (m *Monitor) linkOwnsState() bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.harnessReportsStateLocked() && !m.linkRests
}

func (m *Monitor) harnessReportsState() bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.harnessReportsStateLocked()
}

func (m *Monitor) harnessReportsStateLocked() bool {
	return m.runRecord.ID != "" && m.policy.Signals.StateAuthority == harness.StateByHarness
}

func resolutionDetail(resolution sessionstate.Resolution) string {
	if resolution.Detail == "" {
		return string(resolution.Reason)
	}
	return string(resolution.Reason) + ": " + resolution.Detail
}

func (m *Monitor) traceResolutionSkip(resolution sessionstate.Resolution, reason string) {
	m.Trace(statetrace.Observation{
		Source:  StateSourceResolver,
		Claim:   string(resolution.State),
		Detail:  resolution.Detail,
		Outcome: statetrace.OutcomeSkipped,
		Reason:  reason,
	})
}

func classifierClaim(state string) sessionstate.Claim {
	switch state {
	case protocol.StateWaitingInput:
		return sessionstate.ClaimNeedsInput
	case protocol.StateIdle:
		return sessionstate.ClaimIdle
	case classifier.VerdictParked:
		return sessionstate.ClaimParked
	default:
		return ""
	}
}
