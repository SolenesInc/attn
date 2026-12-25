package sessionmonitor

import "time"

func (m *Monitor) classifiedTurnID() string {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.classifiedTurn
}

func (m *Monitor) finishClassifyingTurn(turnID string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.classifyingTurn == turnID {
		m.classifiedTurn = turnID
	}
}

func (m *Monitor) beginClassifyingTurn(turnID string) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.classifiedTurn == turnID || m.classifyingTurn == turnID {
		return false
	}
	m.classifyingTurn = turnID
	return true
}

func (m *Monitor) clearClassifyingTurn(turnID string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.classifyingTurn == turnID {
		m.classifyingTurn = ""
	}
}

const forcedStopSuppressTTL = 30 * time.Second

func (m *Monitor) MarkForcedStop() {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.forcedStop = m.registry.host.Clock().Wall()
	m.mu.Unlock()
}

func (m *Monitor) ConsumeForcedStop() bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	at := m.forcedStop
	m.forcedStop = time.Time{}
	return !at.IsZero() && m.registry.host.Clock().Wall().Sub(at) <= forcedStopSuppressTTL
}

func (m *Monitor) ClearForcedStop() {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.forcedStop = time.Time{}
	m.mu.Unlock()
}
