package sessionmonitor

import (
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/statetrace"
)

var errRoutineHasNoTurn = errors.New("a routine chat opens no turn; its result goes to the bot's chat")

func (m *Monitor) openTurnLocked(now time.Time, quietStop bool) bool {
	if m.policy.Routine || !attention.OpensTurn(m.state.State) {
		return false
	}
	requested := !m.turn.RequestedAt.IsZero()
	if quietStop && !requested && !attention.OpensTurnAfterNotification(m.state.State) {
		return false
	}
	if !m.turn.SnoozedUntil.IsZero() {
		if m.snoozedLocked() && !attention.BreaksSnooze(m.state.State, m.reason) {
			return false
		}
		m.turn.SnoozedUntil = time.Time{}
		m.stopWakeLocked()
	}
	opened := !m.turnOwedLocked()
	if opened {
		m.turn.OpenedAt = now.UTC()
	}
	m.grantTurnRequestLocked()
	return opened
}

func (m *Monitor) OpenFailedLaunchTurn(now time.Time) {
	if m == nil {
		return
	}
	m.mu.Lock()
	opened := !m.policy.Routine && !m.turnOwedLocked()
	if opened {
		m.turn.OpenedAt = now.UTC()
	}
	view := m.viewLocked()
	m.mu.Unlock()
	if opened {
		m.publish(view)
	}
}

func (m *Monitor) SettleFailedLaunchTurn(now time.Time) {
	if m == nil {
		return
	}
	m.mu.Lock()
	settled := m.turnOwedLocked() && m.settleLocked(m.turn.OpenedAt, now)
	view := m.viewLocked()
	m.mu.Unlock()
	if settled {
		m.publish(view)
	}
}

func (m *Monitor) markCaptureReplyLocked() {
	if m.turnOwedLocked() {
		m.turn.CaptureAt = m.turn.OpenedAt
	}
}

func (m *Monitor) quietNotificationRunLocked() bool {
	return m.input.inNotificationRunLocked() && !attention.CaptureReplyOwed(m.turn.OpenedAt, m.turn.SettledAt, m.turn.CaptureAt)
}

func (m *Monitor) notificationStopLocked() bool {
	return m.input.stopFollowsNotificationLocked() && !attention.RunFailed(m.reason)
}

func (m *Monitor) grantTurnRequestLocked() {
	if m.turn.RequestedAt.IsZero() || !m.turnOwedLocked() {
		return
	}
	m.turn.AgentAt = m.turn.OpenedAt
	m.turn.RequestedAt = time.Time{}
}

func (m *Monitor) botRestsWithoutRunLocked(previous protocol.SessionState) bool {
	return m.policy.Bot && m.state.State == protocol.SessionStateIdle && previous != protocol.SessionStateWorking
}

func (m *Monitor) turnOwedLocked() bool {
	return m.turn.OpenedAt.After(m.turn.SettledAt)
}

func (m *Monitor) turnByAgentLocked() bool {
	return attention.TurnByAgent(m.turn.OpenedAt, m.turn.SettledAt, m.turn.AgentAt)
}

func (m *Monitor) settleForAgentLocked(now time.Time, by Settler) {
	m.turn.SettledAt = now.UTC()
	m.turn.SettledBy = by
	m.turn.AgentAt = m.turn.SettledAt
	m.stopAutoSettleLocked()
}

func (m *Monitor) agentTurnLocked(action protocol.AgentTurnAction, now time.Time) (protocol.AgentTurnOutcome, error) {
	if action == protocol.AgentTurnActionSettle {
		withdrawn := !m.turn.RequestedAt.IsZero()
		m.turn.RequestedAt = time.Time{}
		m.runAskedForTurnLocked(false)
		switch {
		case m.turnOwedLocked() && !m.turnByAgentLocked():
			return "", errors.New("this turn opened when you stopped, not with attn turn open; only the user settles it")
		case m.turnOwedLocked():
			m.settleForAgentLocked(now, SettledByAgent)
			return protocol.AgentTurnOutcomeSettled, nil
		case withdrawn:
			return protocol.AgentTurnOutcomeWithdrawn, nil
		}
		return protocol.AgentTurnOutcomeNotOpen, nil
	}
	if m.policy.Routine {
		return "", errRoutineHasNoTurn
	}
	m.turn.RequestedAt = now.UTC()
	m.runAskedForTurnLocked(true)
	switch {
	case m.snoozedLocked():
		return protocol.AgentTurnOutcomeSnoozed, nil
	case !m.turnOwedLocked() && m.state.State == protocol.SessionStateWorking:
		return protocol.AgentTurnOutcomeOpensAtStop, nil
	case !m.turnOwedLocked():
		m.turn.OpenedAt = now.UTC()
	}
	m.grantTurnRequestLocked()
	return protocol.AgentTurnOutcomeOpened, nil
}

func (m *Monitor) settleLocked(turn, now time.Time) bool {
	if !m.turn.OpenedAt.Equal(turn) {
		return false
	}
	m.turn.SettledAt = now.UTC()
	m.turn.SettledBy = SettledByUser
	m.stopAutoSettleLocked()
	return true
}

func (m *Monitor) snoozeLocked(turn, until, now time.Time) bool {
	if !m.settleLocked(turn, now) {
		return false
	}
	m.turn.SnoozedUntil = until.UTC()
	m.armWakeLocked()
	return true
}

func (m *Monitor) snoozedLocked() bool {
	return m.turn.SnoozedUntil.After(m.registry.host.Clock().Now())
}

func (m *Monitor) armWakeLocked() {
	m.stopWakeLocked()
	deadline := m.turn.SnoozedUntil
	if deadline.IsZero() {
		return
	}
	key := m.keyLocked()
	m.wakeTimer = m.registry.host.AfterFunc("monitorSnoozeWake", max(0, deadline.Sub(m.registry.host.Clock().Now())), func() { m.wakeAtDeadline(key, deadline) })
}

func (m *Monitor) wakeAtDeadline(key Key, deadline time.Time) {
	crashpoint.At("snooze-wake-running")
	view, err := m.Do(Command{Key: key, Kind: Wake, Until: deadline}, deadline)
	if err == nil && m.publish(view) {
		m.traceWake("deadline")
	}
}

func (m *Monitor) wakeLocked(deadline, at time.Time) bool {
	if deadline.IsZero() || !m.turn.SnoozedUntil.Equal(deadline) {
		return false
	}
	m.turn.SnoozedUntil = time.Time{}
	m.stopWakeLocked()
	if attention.OpensTurn(m.state.State) && !m.turn.OpenedAt.After(m.turn.SettledAt) {
		if !at.After(m.turn.SettledAt) {
			at = m.registry.host.Clock().Wall()
		}
		m.turn.OpenedAt = at.UTC()
	}
	m.grantTurnRequestLocked()
	return true
}

func (m *Monitor) stopWakeLocked() {
	if m.wakeTimer != nil {
		m.wakeTimer.Stop()
		m.wakeTimer = nil
	}
}

func (m *Monitor) StopWake() {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.stopWakeLocked()
	m.mu.Unlock()
}

func (m *Monitor) AgentTurn(action protocol.AgentTurnAction, now time.Time) (protocol.AgentTurnOutcome, error) {
	m.mu.Lock()
	outcome, err := m.agentTurnLocked(action, now)
	view := m.viewLocked()
	m.mu.Unlock()
	m.publish(view)
	return outcome, err
}

func (m *Monitor) Surface(now time.Time) (time.Time, error) {
	m.mu.Lock()
	opened, err := m.surfaceLocked(now)
	view, state := m.viewLocked(), m.state.State
	m.mu.Unlock()
	if err != nil {
		return time.Time{}, err
	}
	m.publish(view)
	m.Trace(statetrace.Observation{Source: "supervisor", Claim: string(state), Cause: "surface", Outcome: statetrace.OutcomeApplied})
	return opened, nil
}

func (m *Monitor) surfaceLocked(now time.Time) (time.Time, error) {
	switch {
	case m.policy.Routine:
		return time.Time{}, errRoutineHasNoTurn
	case m.turnOwedLocked() && !m.policy.Bot:
		return time.Time{}, fmt.Errorf("a turn is already owed: it opened at %s", m.turn.OpenedAt.Format(time.RFC3339Nano))
	case m.snoozedLocked():
		return time.Time{}, fmt.Errorf("the user snoozed the agent until %s", m.turn.SnoozedUntil.Format(time.RFC3339Nano))
	case !attention.OpensTurn(m.state.State) && m.state.State != protocol.SessionStateWorking:
		return time.Time{}, fmt.Errorf("the agent is %s", m.state.State)
	}
	m.turn.OpenedAt = now.UTC()
	return m.turn.OpenedAt, nil
}

func (m *Monitor) traceWake(cause string) {
	m.mu.Lock()
	state, label := m.state.State, m.label
	m.mu.Unlock()
	if m.registry.host.Debug() {
		m.logf("snooze woken: session=%s cause=%s", label, cause)
	}
	m.Trace(statetrace.Observation{Source: "user", Claim: string(state), Detail: cause, Cause: "wake", Outcome: statetrace.OutcomeApplied})
}
