package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/sessionstate"
)

// RestLink leaves the state of a session whose harness owns it to the resolver, from the stop of a turn that left work
// running in the background until the harness reports its next turn. The session counts as parked on that work unless a
// verdict on the stop says otherwise.
func (m *Monitor) RestLink(turn LinkTurn, running, classifies bool) bool {
	if m == nil {
		return false
	}
	at := m.registry.host.Clock().Wall()
	return m.UpdateEvidence(func(*Evidence) bool { return !m.takeLinkTurnLocked(turn) && !m.restatesRestLocked(turn) }, movedAt(at, func(e *Evidence) {
		switch {
		case running:
			m.linkRests = true
			recordAgentStopped(e)
			e.TurnEverOpened = true
			e.LastHarnessEvent = nil
			e.LastClassifier = &sessionstate.Observation{Source: sessionstate.SourceHarnessEvent, Claim: sessionstate.ClaimParked, ObservedAt: at}
			e.LastBusyAt, e.PromptIdleAt = m.state.Since, at
			e.BackgroundWork, e.BackgroundEndedAt = true, time.Time{}
			if classifies {
				e.ClassifyingSince = at
			}
		case m.linkRests:
			e.BackgroundWork, e.BackgroundEndedAt = false, at
		}
	}))
}

// restatesRestLocked accepts the turn a restarted daemon already recorded, whose rest it no longer knows.
func (m *Monitor) restatesRestLocked(turn LinkTurn) bool {
	return !m.linkRests && m.runRecord.ID == turn.Run && m.runRecord.Sequence == turn.Seq
}

func (m *Monitor) takeLinkTurnLocked(turn LinkTurn) bool {
	if turn.Run == "" || turn.Seq == 0 || m.runRecord.ID != turn.Run || m.runRecord.Sequence >= turn.Seq {
		return false
	}
	m.runRecord.Sequence = turn.Seq
	return true
}
