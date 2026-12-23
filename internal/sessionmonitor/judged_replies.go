package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

type judgedReplies struct {
	observed     time.Time
	applied      time.Time
	watchedSince time.Time
}

func judgedRepliesThrough(through, watchedSince time.Time) judgedReplies {
	return judgedReplies{observed: through, applied: through, watchedSince: watchedSince}
}

func (j *judgedReplies) observeLocked(through time.Time) {
	if through.After(j.observed) {
		j.observed = through
	}
}

func (j *judgedReplies) applyLocked(through time.Time) bool {
	if !through.After(j.applied) {
		return false
	}
	j.applied = through
	return true
}

func (m *Monitor) unjudgedReplies() harness.UnjudgedReplies {
	m.mu.Lock()
	defer m.mu.Unlock()
	return harness.UnjudgedReplies{After: m.judged.observed, Before: m.judged.watchedSince}
}

func settledState(state protocol.SessionState) bool {
	return state == protocol.SessionStateIdle || state == protocol.SessionStateWaitingInput || state == protocol.SessionStateUnknown
}
