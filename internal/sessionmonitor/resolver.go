package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/stepclock"
)

const ResolverTimer stepclock.Name = "session-resolver"

func (m *Monitor) ResolveSoon() {
	if m == nil {
		return
	}
	m.mu.Lock()
	m.resolveSoonLocked()
	m.mu.Unlock()
}

func (m *Monitor) resolveSoonLocked() {
	m.resolveAt, m.resolvePending = time.Time{}, true
	m.registry.rearm()
}

func (r *Registry) next() (time.Time, bool) {
	var earliest time.Time
	found := false
	for _, m := range r.each() {
		m.mu.Lock()
		if m.resolvePending && (!found || m.resolveAt.Before(earliest)) {
			earliest, found = m.resolveAt, true
		}
		m.mu.Unlock()
	}
	return earliest, found
}

func (r *Registry) Run() {
	timer := r.host.Clock().AfterFunc(ResolverTimer, time.Hour, r.rearm)
	timer.Stop()
	defer timer.Stop()
	defer r.endResolving()
	resolved := func() {}
	for {
		pausepoint.At(pausepoint.SessionResolverPass)
		ran := r.host.Do("runSessionResolver", func() { r.ResolveDue(r.host.Clock().Wall()) })
		if !ran {
			resolved()
			return
		}
		if next, ok := r.next(); ok {
			timer.Reset(next.Sub(r.host.Clock().Wall()))
		} else {
			timer.Stop()
		}
		resolved()
		select {
		case <-r.host.Done():
			return
		case resolved = <-r.wake:
		}
	}
}

func (r *Registry) endResolving() {
	r.resolverEnded.Store(true)
	r.dropWake()
}

func (r *Registry) dropWake() {
	select {
	case resolved := <-r.wake:
		resolved()
	default:
	}
}

func (r *Registry) ResolveDue(now time.Time) {
	for _, m := range r.each() {
		m.mu.Lock()
		due := m.resolvePending && !m.resolveAt.After(now)
		if due {
			m.resolvePending = false
		}
		m.mu.Unlock()
		if !due {
			continue
		}
		at := m.resolve(now)
		m.mu.Lock()
		if !m.resolvePending && !at.IsZero() {
			m.resolveAt, m.resolvePending = at, true
		}
		m.mu.Unlock()
	}
}

func (m *Monitor) resolve(now time.Time) time.Time {
	m.mu.Lock()
	m.watch.mu.Lock()
	evidence := Evidence{m.watch.terminal, m.evidence}
	m.watch.mu.Unlock()
	completion, judgedThrough := m.completions.observed, m.judged.observed
	current, policy, unseenRun := m.state.State, sessionstate.PolicyFor(m.policy.Signals), m.unseenRun
	m.mu.Unlock()
	resolution := sessionstate.Resolve(evidence.TerminalEvidence, evidence.ConversationEvidence, policy, now)
	if sessionstate.ClassifierVerdictPending(evidence.ConversationEvidence, policy, now) {
		completion = 0
	}
	owned := m.publishResolution(current, unseenRun, resolution, completion, judgedThrough, sessionstate.DwellFor(resolution.State, evidence.TerminalEvidence, evidence.ConversationEvidence, policy), now)
	if !owned {
		return time.Time{}
	}
	next, _ := sessionstate.NextChange(evidence.TerminalEvidence, evidence.ConversationEvidence, policy, now)
	return next
}
