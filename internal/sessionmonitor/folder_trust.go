package sessionmonitor

import (
	"context"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	folderTrustFirstRead  = 10 * time.Second
	folderTrustSecondRead = 90 * time.Second
	folderTrustReadBudget = 5 * time.Second
	folderTrustReadTimer  = stepclock.Name("folder-trust-read")
)

func (m *Monitor) watchFolderTrustQuestionLocked(agent string) {
	if _, reads := m.folderTrustReader(agent); !reads {
		return
	}
	m.stopFolderTrustReadLocked()
	m.armFolderTrustReadLocked(folderTrustFirstRead, func() {
		m.readFolderTrustQuestion(agent, folderTrustSecondRead-folderTrustFirstRead)
	})
}

func (m *Monitor) armFolderTrustReadLocked(delay time.Duration, read func()) {
	host := m.registry.host
	m.folderTrustRead = host.Clock().AfterFunc(folderTrustReadTimer, delay, func() { host.Do(string(folderTrustReadTimer), read) })
}

func (m *Monitor) stopFolderTrustReadLocked() {
	if m.folderTrustRead != nil {
		m.folderTrustRead.Stop()
		m.folderTrustRead = nil
	}
}

func (m *Monitor) readFolderTrustQuestion(agent string, nextReadAfter time.Duration) {
	m.mu.Lock()
	if !m.awaitingHarness || m.stopped {
		m.mu.Unlock()
		return
	}
	terminal := m.primaryTerminalLocked()
	m.folderTrustRead = nil
	if nextReadAfter > 0 {
		m.armFolderTrustReadLocked(nextReadAfter, func() { m.readFolderTrustQuestion(agent, 0) })
	}
	m.mu.Unlock()

	if m.screenShowsFolderTrustQuestion(agent, terminal) {
		m.recordFolderTrustQuestion()
	}
}

func (m *Monitor) screenShowsFolderTrustQuestion(agent string, terminal harness.TerminalID) bool {
	ctx, cancel := context.WithTimeout(m.registry.host.Context(), folderTrustReadBudget)
	defer cancel()
	screen, err := m.registry.host.ReadScreen(ctx, terminal)
	if err != nil {
		m.registry.host.Logf("folder trust read failed: session=%s err=%v", m.session, err)
		return false
	}
	reader, reads := m.folderTrustReader(agent)
	return reads && reader.ShowsFolderTrustQuestion(screen)
}

func (m *Monitor) folderTrustReader(agent string) (harness.FolderTrustReader, bool) {
	return harness.As[harness.FolderTrustReader](m.registry.host.Adapter(m.session, agent))
}

func (m *Monitor) recordFolderTrustQuestion() {
	at := m.registry.host.Clock().Wall()
	m.UpdateEvidence(func(e *Evidence) bool {
		return !m.awaitingHarness || showsFolderTrust(e)
	}, movedAt(at, func(e *Evidence) {
		e.LastHarnessEvent = &sessionstate.Observation{
			Source:     sessionstate.SourceHarnessEvent,
			Claim:      sessionstate.ClaimFolderTrust,
			ObservedAt: at,
		}
	}))
}

func (m *Monitor) ResumeAtFolderTrustQuestion(agent string, terminal harness.TerminalID) bool {
	if m == nil || !m.screenShowsFolderTrustQuestion(agent, terminal) {
		return false
	}
	m.HarnessStarting(agent)
	m.recordFolderTrustQuestion()
	return true
}

func (m *Monitor) clearFolderTrustQuestion() {
	m.UpdateEvidence(func(e *Evidence) bool { return !showsFolderTrust(e) }, func(e *Evidence) { e.LastHarnessEvent = nil })
}

func showsFolderTrust(e *Evidence) bool {
	return e.LastHarnessEvent != nil && e.LastHarnessEvent.Claim == sessionstate.ClaimFolderTrust
}
