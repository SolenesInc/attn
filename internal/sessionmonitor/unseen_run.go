package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

func (m *Monitor) recordUnseenRunLocked(evidence Evidence, now time.Time) {
	if !m.policy.ReplaysStates || m.state.State == protocol.SessionStateWorking {
		return
	}
	resolution := sessionstate.Resolve(evidence.TerminalEvidence, evidence.ConversationEvidence, sessionstate.PolicyFor(m.policy.Signals), now)
	if resolution.State != protocol.SessionStateWorking || resolution.Hold || resolution.Reason == sessionstate.ReasonHeartbeatBusy {
		return
	}
	m.unseenRun = resolution
}

func (m *Monitor) forgetUnseenRun(run sessionstate.Resolution) {
	m.mu.Lock()
	if m.unseenRun == run {
		m.unseenRun = sessionstate.Resolution{}
	}
	m.mu.Unlock()
}

func resolverChange(resolution sessionstate.Resolution, completion int64, judgedThrough time.Time) Change {
	return Change{
		State:            string(resolution.State),
		Cause:            resolverObservation{reason: string(resolution.Reason)},
		Origin:           Origin{Source: StateSourceResolver, Detail: resolutionDetail(resolution)},
		ServerCompletion: completion,
		JudgedThrough:    judgedThrough,
	}
}
