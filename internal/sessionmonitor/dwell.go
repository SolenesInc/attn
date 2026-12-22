package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const ReviewerDwellTimer stepclock.Name = "reviewer-dwell"

type dwellPending struct {
	state protocol.SessionState
	ends  stepclock.Timer
	ended bool
}

func (m *Monitor) dwellReady(state protocol.SessionState, dwell time.Duration) bool {
	host := m.registry.host
	m.mu.Lock()
	defer m.mu.Unlock()
	if dwell <= 0 {
		m.clearDwellLocked()
		return true
	}
	if m.dwell == nil || m.dwell.state != state {
		m.clearDwellLocked()
		pending := &dwellPending{state: state}
		pending.ends = host.Clock().AfterFunc(ReviewerDwellTimer, dwell, func() {
			m.mu.Lock()
			pending.ended = true
			m.mu.Unlock()
			host.Do(string(ReviewerDwellTimer), m.ResolveSoon)
		})
		m.dwell = pending
		return false
	}
	if !m.dwell.ended {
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
	if m.dwell != nil {
		m.dwell.ends.Stop()
	}
	m.dwell = nil
}
