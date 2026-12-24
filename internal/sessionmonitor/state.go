package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/statetrace"
)

type Cause interface {
	isSessionStateCause()
}

type LiveSignal struct{}

type resolverObservation struct {
	reason string
}

type LinkTurn struct {
	Run string
	Seq uint64
	// Silent: the run that ended said nothing to the person, so its stop opens no turn.
	Silent bool
}

type StartupRecovery struct{}

// LinkCompaction is a compaction that a harness owning the session's state reports while no run is open.
type LinkCompaction struct{}

// RoutineStart is whether an agent started for a run of the resting bot's routine, in a chat that is not the bot's own.
type RoutineStart struct{}

type RuntimeLost struct{}

type pluginDriverSilent struct{}

func (LiveSignal) isSessionStateCause()          {}
func (pluginDriverSilent) isSessionStateCause()  {}
func (resolverObservation) isSessionStateCause() {}
func (LinkTurn) isSessionStateCause()            {}
func (LinkCompaction) isSessionStateCause()      {}
func (RoutineStart) isSessionStateCause()        {}
func (StartupRecovery) isSessionStateCause()     {}
func (RuntimeLost) isSessionStateCause()         {}

type Change struct {
	State            string
	Cause            Cause
	RequestStartedAt time.Time
	Origin           Origin
	ServerCompletion int64
	JudgedThrough    time.Time
}

type Origin struct {
	Source     string
	Detail     string
	ObservedAt time.Time
}

type Effects struct {
	Touch     bool
	Broadcast bool
}

func EffectsOf(cause Cause) (Effects, bool) {
	switch cause.(type) {
	case LiveSignal:
		return Effects{Touch: true, Broadcast: true}, true
	case resolverObservation:
		return Effects{Broadcast: true}, true
	case LinkTurn:
		return Effects{Touch: true, Broadcast: true}, true
	case LinkCompaction:
		return Effects{Broadcast: true}, true
	case RoutineStart:
		return Effects{Touch: true, Broadcast: true}, true
	case StartupRecovery:
		return Effects{}, true
	case RuntimeLost:
		return Effects{Broadcast: true}, true
	case pluginDriverSilent:
		return Effects{Broadcast: true}, true
	default:
		return Effects{}, false
	}
}

func CauseName(cause Cause) string {
	switch cause.(type) {
	case LiveSignal:
		return "live_signal"
	case resolverObservation:
		return "resolver_observation"
	case LinkTurn:
		return "link_turn"
	case LinkCompaction:
		return "link_compaction"
	case RoutineStart:
		return "routine_start"
	case StartupRecovery:
		return "startup_recovery"
	case RuntimeLost:
		return "runtime_lost"
	case pluginDriverSilent:
		return "plugin_driver_silent"
	default:
		return "unknown"
	}
}

func Resolved(cause Cause) bool {
	_, resolved := cause.(resolverObservation)
	return resolved
}

func (m *Monitor) ApplyState(change Change) bool {
	if m == nil {
		return false
	}
	return m.applyStates([]Change{change})
}

func (m *Monitor) applyStates(changes []Change) bool {
	if len(changes) == 0 {
		return false
	}
	known := changes[:0:0]
	for _, change := range changes {
		if _, ok := EffectsOf(change.Cause); !ok {
			m.logf("state update discarded: session=%s state=%s cause=unknown", m.Label(), change.State)
			m.TraceChange(change, statetrace.OutcomeDiscarded, "unknown_cause")
			continue
		}
		known = append(known, change)
	}
	if len(known) == 0 {
		return false
	}
	last := known[len(known)-1]
	m.mu.Lock()
	var view View
	var endedSnooze time.Time
	var ended []Run
	var passedThrough []statetrace.Observation
	accepted := false
	for i, change := range known {
		if !m.applyStateLocked(change, &endedSnooze, &ended) {
			continue
		}
		accepted = true
		if i < len(known)-1 {
			if obs, ok := m.appliedObservationLocked(m.state); ok {
				passedThrough = append(passedThrough, obs)
			}
		}
	}
	if accepted {
		view = m.viewLocked()
	}
	m.mu.Unlock()
	for _, obs := range passedThrough {
		m.logf("%s", obs.LogLine(protocol.SessionID(m.Label())))
	}
	m.reportRuns(ended)
	if !accepted || !m.publish(view) {
		m.logf("state update discarded: session=%s state=%s cause=%s", m.Label(), last.State, CauseName(last.Cause))
		m.TraceChange(last, statetrace.OutcomeDiscarded, "store_rejected")
		return false
	}
	if !endedSnooze.IsZero() && m.registry.host.Debug() {
		cause := "broken"
		if !endedSnooze.After(m.registry.host.Clock().Now()) {
			cause = "expired"
		}
		m.logf("snooze %s: session=%s state=%s reason=%s", cause, m.Label(), last.State, view.State.V.Reason)
	}
	return true
}

func (m *Monitor) takesRoutineStartLocked(state string) bool {
	if !m.policy.Bot {
		return false
	}
	switch m.state.State {
	case protocol.SessionStateIdle:
		return state == protocol.StateWaitingInput
	case protocol.SessionStateWaitingInput:
		return state == protocol.StateIdle && m.state.Cause != CauseName(resolverObservation{})
	default:
		return false
	}
}

func (m *Monitor) applyStateLocked(change Change, endedSnooze *time.Time, ended *[]Run) bool {
	previous := m.state.State
	if resolver, ok := change.Cause.(resolverObservation); ok {
		m.reason = resolver.reason
	}
	if _, ok := change.Cause.(LinkCompaction); ok {
		return m.compactionStateLocked(change)
	}
	if _, ok := change.Cause.(RoutineStart); ok && !m.takesRoutineStartLocked(change.State) {
		return false
	}
	if !m.changeStateLocked(change.State, change.Cause, change.RequestStartedAt, m.registry.host.Clock().Wall()) {
		return false
	}
	if _, ok := change.Cause.(LinkTurn); ok && m.state.State == protocol.SessionStateWorking {
		m.takeInitialPromptLocked(&m.evidence)
	}
	m.state.Origin = change.Origin
	m.state.Cause = CauseName(change.Cause)
	if effects, _ := EffectsOf(change.Cause); effects.Touch {
		m.touchedAt = m.registry.host.Clock().Wall()
	}
	deadline := m.turn.SnoozedUntil
	link, _ := change.Cause.(LinkTurn)
	stop := runStop{quiet: link.Silent || m.policy.QuietNotifications && m.notificationStopLocked()}
	stop.openedTurn = !m.botRestsWithoutRunLocked(previous) && m.openTurnLocked(m.registry.host.Clock().Wall(), m.evidence.IdleCompaction || stop.quiet)
	if !deadline.IsZero() && m.turn.SnoozedUntil.IsZero() {
		*endedSnooze = deadline
	}
	m.syncAutoSettleLocked()
	*ended = append(*ended, m.observeRunLocked(previous, change.Cause, stop, m.registry.host.Clock().Wall())...)
	m.completions.applyLocked(change.ServerCompletion)
	m.judged.applyLocked(change.JudgedThrough)
	return true
}
