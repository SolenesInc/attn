package sessionmonitor

import (
	"github.com/victorarias/attn/internal/stepclock"
	"maps"
	"time"

	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

type CostSave struct {
	Checkpoint sessioncost.Checkpoint
	Durable    bool
}

type Saver interface {
	SaveRuntime(session protocol.SessionID, saved, view View, cost *CostSave) error
	ReleaseSave(session protocol.SessionID, epoch string, revision uint64) func()
	MovePending(from, to protocol.SessionID, remaining, moved []SavedConversation) error
}

func runAfter(fn func()) {
	if fn != nil {
		fn()
	}
}

func releaseView(view, saved View) View {
	if saved.Epoch.V == "" {
		return view
	}
	if view.Epoch.V == "" {
		return saved
	}
	if saved.Epoch.V == view.Epoch.V && saved.Revision.V > view.Revision.V {
		return saved
	}
	return view
}

func (m *Monitor) releaseSaveLocked(view View) func() {
	if m == nil || m.registry.saver == nil || view.Epoch.V == "" {
		return nil
	}
	if session := m.Session(); session != "" {
		return m.registry.saver.ReleaseSave(session, view.Epoch.V, view.Revision.V)
	}
	return nil
}

func (m *Monitor) releaseSaveIfIdle(view View) {
	if m == nil || view.Epoch.V == "" {
		return
	}
	m.lockCommit()
	m.mu.Lock()
	awaitsApply := m.savesAwaitApplyLocked()
	m.mu.Unlock()
	var after func()
	if !awaitsApply {
		after = m.releaseSaveLocked(view)
	}
	m.unlockCommit()
	runAfter(after)
}

type savedView struct {
	view       View
	force      bool
	cost       sessioncost.Checkpoint
	retry      stepclock.Timer
	retryDelay time.Duration
}

func (m *Monitor) Session() protocol.SessionID {
	if m == nil {
		return ""
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.session
}

type conversationApply struct {
	revision  uint64
	resolving bool
	applied   bool
	done      chan struct{}
}

var headMoved = &conversationApply{done: closedChannel()}

func closedChannel() chan struct{} {
	done := make(chan struct{})
	close(done)
	return done
}

func (m *Monitor) savesAwaitApplyLocked() bool {
	return m.conversationApplying != nil && !m.conversationApplying.resolving
}

func (m *Monitor) publish(view View) bool {
	applied, _ := m.publishOrQueue(view)
	return applied
}

func (m *Monitor) publishAcknowledged(view View) bool {
	for {
		applied, queued := m.publishOrQueue(view)
		if queued == nil {
			return applied
		}
		pausepoint.At(pausepoint.ConversationApplyAwaited)
		<-queued.done
		if queued.revision >= view.Revision.V {
			return queued.applied
		}
		m.mu.Lock()
		view = m.viewLocked()
		m.mu.Unlock()
	}
}

func (m *Monitor) lockCommit() {
	m.commitGate <- struct{}{}
}

func (m *Monitor) unlockCommit() {
	<-m.commitGate
}

func (m *Monitor) publishOrQueue(view View) (bool, *conversationApply) {
	m.lockCommit()
	m.mu.Lock()
	stopped, session := m.stopped, m.session
	m.mu.Unlock()
	if !stopped && session == "" {
		m.traceApplied(view)
		m.saveProgress()
		m.unlockCommit()
		if !view.Turn.V.OpenedAt.IsZero() {
			pausepoint.At(pausepoint.ConversationCandidateTurn)
		}
		m.react(view)
		return true, nil
	}
	if stopped || !m.saveLocked(view) {
		m.mu.Lock()
		awaitsApply := m.savesAwaitApplyLocked()
		saved := m.saved.view
		m.mu.Unlock()
		var after func()
		if !awaitsApply {
			after = m.releaseSaveLocked(saved)
		}
		m.unlockCommit()
		runAfter(after)
		return false, nil
	}
	m.mu.Lock()
	if m.saved.view.Revision.V > view.Revision.V {
		view = m.saved.view
	}
	alreadyApplied := m.appliedRevision >= view.Revision.V && !m.saved.force && view.PendingConversation.V.NativeID == ""
	awaitsApply := m.savesAwaitApplyLocked()
	m.mu.Unlock()
	if alreadyApplied {
		var after func()
		if !awaitsApply {
			after = m.releaseSaveLocked(view)
		}
		m.unlockCommit()
		runAfter(after)
		return true, nil
	}
	if !m.savePending() {
		m.mu.Lock()
		awaitsApply := m.savesAwaitApplyLocked()
		saved := m.saved.view
		m.mu.Unlock()
		var after func()
		if !awaitsApply {
			after = m.releaseSaveLocked(releaseView(view, saved))
		}
		m.unlockCommit()
		runAfter(after)
		return false, nil
	}
	m.mu.Lock()
	if view.PendingConversation.V != m.pendingHeadLocked() {
		awaitsApply := m.savesAwaitApplyLocked()
		saved := m.saved.view
		m.mu.Unlock()
		var after func()
		if !awaitsApply {
			after = m.releaseSaveLocked(releaseView(view, saved))
		}
		m.unlockCommit()
		runAfter(after)
		return true, headMoved
	}
	if applying := m.conversationApplying; applying != nil {
		awaitsApply := m.savesAwaitApplyLocked()
		m.mu.Unlock()
		var after func()
		if !awaitsApply {
			after = m.releaseSaveLocked(view)
		}
		m.unlockCommit()
		runAfter(after)
		return true, applying
	}
	if view.PendingConversation.V.NativeID == "" {
		m.mu.Unlock()
		applied, after := m.applyCommittedLocked(view)
		var releaseAfter func()
		if !applied {
			releaseAfter = m.releaseSaveLocked(view)
		}
		m.unlockCommit()
		runAfter(after)
		runAfter(releaseAfter)
		return applied, nil
	}
	apply := &conversationApply{revision: view.Revision.V, done: make(chan struct{})}
	m.conversationApplying = apply
	m.mu.Unlock()
	m.unlockCommit()
	settled := m.registry.host.Clock().Hold()
	if m.registry.host.Go("applyMonitorConversation", func() {
		defer settled()
		m.applyConversation(view, apply)
	}) {
		return true, apply
	}
	settled()
	m.lockCommit()
	m.mu.Lock()
	m.conversationApplying = nil
	releaseTarget := releaseView(view, m.saved.view)
	m.mu.Unlock()
	after := m.releaseSaveLocked(releaseTarget)
	m.unlockCommit()
	close(apply.done)
	runAfter(after)
	return false, nil
}

func (m *Monitor) applyCommittedLocked(view View) (bool, func()) {
	applied, after := m.home.ApplyView(view)
	m.react(view)
	if applied {
		m.mu.Lock()
		if view.Revision.V > m.appliedRevision {
			m.appliedRevision = view.Revision.V
		}
		m.mu.Unlock()
	}
	return applied, after
}

func (m *Monitor) applyConversation(view View, apply *conversationApply) {
	m.lockCommit()
	m.mu.Lock()
	if m.saved.view.Revision.V > view.Revision.V && m.saved.view.PendingConversation.V == view.PendingConversation.V {
		view = m.saved.view
	}
	m.mu.Unlock()
	applied, after := m.applyCommittedLocked(view)
	m.mu.Lock()
	apply.resolving = applied
	m.mu.Unlock()
	m.unlockCommit()
	runAfter(after)
	if applied {
		if outcome := m.home.ResolveConversation(view); outcome.Conversation != "" {
			m.registry.host.ConversationApplied(m, outcome)
		}
	}
	m.lockCommit()
	m.mu.Lock()
	m.conversationApplying = nil
	next := m.pendingHeadLocked()
	newer := m.revision > view.Revision.V
	releaseTarget := releaseView(view, m.saved.view)
	if !applied {
		m.retrySaveLocked()
	}
	shouldRefresh := applied && (newer || next != view.PendingConversation.V)
	m.mu.Unlock()
	var releaseAfter func()
	if !shouldRefresh {
		releaseAfter = m.releaseSaveLocked(releaseTarget)
	}
	m.unlockCommit()
	apply.applied = applied
	close(apply.done)
	runAfter(releaseAfter)
	if shouldRefresh {
		if !m.Refresh() {
			m.releaseSaveIfIdle(releaseTarget)
		}
	}
}

func (m *Monitor) save(view View) bool {
	m.lockCommit()
	defer m.unlockCommit()
	return m.saveLocked(view)
}

func (m *Monitor) saveLocked(view View) bool {
	saver := m.registry.saver
	m.mu.Lock()
	session := m.session
	m.mu.Unlock()
	if saver == nil || session == "" {
		m.traceApplied(view)
		return true
	}
	m.saveMu.Lock()
	defer m.saveMu.Unlock()
	m.mu.Lock()
	saved, force, stopped := m.saved.view, m.saved.force, m.stopped
	checkpoint := sessioncost.Checkpoint{Initialized: m.costInitialized, Sources: m.cost}
	var cost *CostSave
	if m.saved.cost.Initialized != checkpoint.Initialized || !maps.Equal(m.saved.cost.Sources, checkpoint.Sources) {
		durable := m.saved.cost.Initialized != checkpoint.Initialized || len(m.saved.cost.Sources) != len(checkpoint.Sources)
		for id, source := range checkpoint.Sources {
			prior := m.saved.cost.Sources[id]
			durable = durable || prior == nil || prior.Root != source.Root || prior.Initialized != source.Initialized || prior.UsageUnavailable != source.UsageUnavailable || prior.MeasurementIncomplete != source.MeasurementIncomplete
		}
		cost = &CostSave{Checkpoint: checkpoint, Durable: durable}
	}
	m.mu.Unlock()
	if stopped {
		return false
	}
	if !force && saved.Revision.V >= view.Revision.V {
		return true
	}
	err := saver.SaveRuntime(session, saved, view, cost)
	if err == nil {
		pausepoint.At(pausepoint.MonitorRuntimeSaved + ":" + string(view.State.V.State))
	}
	m.mu.Lock()
	if err != nil {
		m.retrySaveLocked()
		m.mu.Unlock()
		m.logf("monitor save failed: session=%s: %v", session, err)
		return false
	}
	m.saved.view = view
	m.saved.force = false
	m.saved.cost = checkpoint
	m.stopSaveRetryLocked()
	m.mu.Unlock()
	m.traceApplied(view)
	return true
}

func (m *Monitor) retrySaveLocked() {
	host := m.registry.host
	if m.saved.retry != nil || m.stopped || host.Ended() {
		return
	}
	if m.saved.retryDelay == 0 {
		m.saved.retryDelay = jobs.DefaultBackoffBase
	} else {
		m.saved.retryDelay = min(m.saved.retryDelay*2, jobs.DefaultBackoffCap)
	}
	var timer stepclock.Timer
	timer = host.AfterFunc("monitorSaveRetry", m.saved.retryDelay, func() {
		m.mu.Lock()
		if m.saved.retry != timer {
			m.mu.Unlock()
			return
		}
		m.saved.retry = nil
		m.mu.Unlock()
		m.Refresh()
	})
	m.saved.retry = timer
}

func (m *Monitor) stopSaveRetryLocked() {
	if m.saved.retry != nil {
		m.saved.retry.Stop()
		m.saved.retry = nil
	}
	m.saved.retryDelay = 0
}

func (m *Monitor) Refresh() bool {
	if m == nil {
		return false
	}
	m.mu.Lock()
	view := m.viewLocked()
	m.mu.Unlock()
	return m.publish(view)
}
