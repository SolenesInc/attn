package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const ReviewerDwellTimer stepclock.Name = "reviewer-dwell"

type dwellPending struct {
	state protocol.SessionState
	until time.Time
	ends  stepclock.Timer
}

func (m *Monitor) dwellReady(state protocol.SessionState, dwell time.Duration) bool {
	host := m.registry.host
	now := host.Clock().Now()
	m.mu.Lock()
	defer m.mu.Unlock()
	if dwell <= 0 {
		m.clearDwellLocked()
		return true
	}
	if m.dwell.state != state || m.dwell.until.IsZero() {
		m.clearDwellLocked()
		until := now.Add(dwell)
		m.dwell = dwellPending{state: state, until: until, ends: host.Clock().AfterFuncAt(ReviewerDwellTimer, until, func() {
			host.Do(string(ReviewerDwellTimer), m.ResolveSoon)
		})}
		return false
	}
	if now.Before(m.dwell.until) {
		return false
	}
	m.clearDwellLocked()
	return true
}

func (m *Monitor) clearDwell() {
	m.mu.Lock()
	m.clearDwellLocked()
	m.mu.Unlock()
}

func (m *Monitor) clearDwellLocked() {
	if m.dwell.ends != nil {
		m.dwell.ends.Stop()
	}
	m.dwell = dwellPending{}
}
