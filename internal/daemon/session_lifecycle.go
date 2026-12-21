package daemon

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

type sessionPhase uint8

const (
	sessionPhaseClosed sessionPhase = iota
	sessionPhaseLaunching
	sessionPhaseLive
	sessionPhaseHidden
	sessionPhaseRecoverable
	sessionPhaseClosing
)

func (p sessionPhase) String() string {
	switch p {
	case sessionPhaseClosed:
		return "closed"
	case sessionPhaseLaunching:
		return "launching"
	case sessionPhaseLive:
		return "live"
	case sessionPhaseHidden:
		return "hidden"
	case sessionPhaseRecoverable:
		return "recoverable"
	case sessionPhaseClosing:
		return "closing"
	default:
		return "unknown"
	}
}

var sessionPhaseTransitions = map[sessionPhase][]sessionPhase{
	sessionPhaseClosed: {
		sessionPhaseLaunching,
		sessionPhaseLive,
		sessionPhaseClosing,
	},
	sessionPhaseLaunching: {
		sessionPhaseLive,
		sessionPhaseRecoverable,
		sessionPhaseClosing,
		sessionPhaseClosed,
	},
	sessionPhaseLive: {
		sessionPhaseHidden,
		sessionPhaseRecoverable,
		sessionPhaseClosing,
		sessionPhaseClosed,
	},
	sessionPhaseHidden: {
		sessionPhaseLive,
		sessionPhaseRecoverable,
		sessionPhaseClosing,
		sessionPhaseClosed,
	},
	sessionPhaseRecoverable: {
		sessionPhaseLaunching,
		sessionPhaseLive,
		sessionPhaseHidden,
		sessionPhaseClosing,
		sessionPhaseClosed,
	},
	sessionPhaseClosing: {
		sessionPhaseClosed,
	},
}

func canTransitionSessionPhase(from, to sessionPhase) bool {
	return slices.Contains(sessionPhaseTransitions[from], to)
}

type illegalSessionTransitionError struct {
	sessionID protocol.SessionID
	from      sessionPhase
	to        sessionPhase
}

func (e *illegalSessionTransitionError) Error() string {
	return fmt.Sprintf("session %s cannot transition from %s to %s", e.sessionID, e.from, e.to)
}

type sessionLivenessFacts struct {
	Open        bool
	Closing     bool
	HasLaunch   bool
	State       protocol.SessionState
	Kind        protocol.SessionKind
	Host        string
	HasView     bool
	ViewLive    bool
	RuntimeLive bool
	HasLivePTY  bool
}

func sessionRuntimeLive(f sessionLivenessFacts) bool {
	if !f.Open || f.Closing || f.HasLaunch {
		return false
	}
	if f.State == protocol.SessionStateRecoverable {
		return false
	}
	if f.Host != "" {
		if f.HasView {
			return f.ViewLive
		}
		return f.RuntimeLive
	}
	if f.Kind == protocol.SessionKindChat {
		if f.HasView {
			return f.ViewLive
		}
		return true
	}
	return f.HasLivePTY
}

type sessionLifecycleCoordinator struct {
	mu      sync.Mutex
	entries map[protocol.SessionID]*sessionLifecycleEntry
}

type sessionLifecycleEntry struct {
	phase        sessionPhase
	phaseKnown   bool
	gate         chan struct{}
	refs         int
	launch       *launchRun
	closeWaiting int
	tearingDown  chan struct{}
	releasing    int
}

type launchRun struct {
	cancel   context.CancelFunc
	done     chan struct{}
	closing  bool
	attached bool
}

type sessionLifecycleLease struct {
	coordinator *sessionLifecycleCoordinator
	sessionID   protocol.SessionID
	entry       *sessionLifecycleEntry
	once        sync.Once
}

func (e *sessionLifecycleEntry) idle() bool {
	return e.refs == 0 && e.launch == nil && e.closeWaiting == 0 && e.tearingDown == nil && e.releasing == 0 && e.phase == sessionPhaseClosed
}

func (c *sessionLifecycleCoordinator) entryLocked(id protocol.SessionID) *sessionLifecycleEntry {
	if c.entries == nil {
		c.entries = make(map[protocol.SessionID]*sessionLifecycleEntry)
	}
	entry := c.entries[id]
	if entry == nil {
		entry = &sessionLifecycleEntry{gate: make(chan struct{}, 1)}
		c.entries[id] = entry
	}
	return entry
}

func (c *sessionLifecycleCoordinator) gcLocked(id protocol.SessionID, entry *sessionLifecycleEntry) {
	if entry != nil && entry.idle() && c.entries[id] == entry {
		delete(c.entries, id)
	}
}

func (c *sessionLifecycleCoordinator) transitionLocked(id protocol.SessionID, entry *sessionLifecycleEntry, to sessionPhase) error {
	from := entry.phase
	if !canTransitionSessionPhase(from, to) {
		return &illegalSessionTransitionError{sessionID: id, from: from, to: to}
	}
	entry.phase = to
	entry.phaseKnown = true
	return nil
}

func (c *sessionLifecycleCoordinator) phaseOf(id protocol.SessionID) (sessionPhase, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	if entry == nil {
		return sessionPhaseClosed, false
	}
	return entry.phase, entry.phaseKnown
}

func (c *sessionLifecycleCoordinator) seedPhase(id protocol.SessionID, phase sessionPhase) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if entry := c.entries[id]; entry != nil && entry.phaseKnown {
		return
	}
	if phase == sessionPhaseClosed {
		return
	}
	entry := c.entryLocked(id)
	entry.phase = phase
	entry.phaseKnown = true
}

func (c *sessionLifecycleCoordinator) observeRuntimePhase(id protocol.SessionID, observed sessionPhase) sessionPhase {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	if entry != nil && (entry.tearingDown != nil || entry.phase == sessionPhaseClosing) {
		return sessionPhaseClosing
	}
	if entry != nil && (entry.phase == sessionPhaseLaunching || (entry.launch != nil && !entry.launch.attached)) {
		return sessionPhaseLaunching
	}
	if observed == sessionPhaseClosed {
		if entry != nil && entry.phase != sessionPhaseClosed && canTransitionSessionPhase(entry.phase, sessionPhaseClosed) {
			entry.phase = sessionPhaseClosed
			entry.phaseKnown = false
			c.gcLocked(id, entry)
		}
		return sessionPhaseClosed
	}
	entry = c.entryLocked(id)
	if !entry.phaseKnown {
		entry.phase = observed
		entry.phaseKnown = true
		return observed
	}
	if entry.phase == observed {
		return observed
	}
	if canTransitionSessionPhase(entry.phase, observed) {
		entry.phase = observed
		return observed
	}
	return entry.phase
}

func (c *sessionLifecycleCoordinator) syncMonitorLiveness(id protocol.SessionID, recoverable, hidden bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	if entry == nil || !entry.phaseKnown || entry.tearingDown != nil || entry.phase == sessionPhaseLaunching || (entry.launch != nil && !entry.launch.attached) {
		return
	}
	switch {
	case recoverable && (entry.phase == sessionPhaseLive || entry.phase == sessionPhaseHidden):
		_ = c.transitionLocked(id, entry, sessionPhaseRecoverable)
	case !recoverable && entry.phase == sessionPhaseRecoverable:
		if hidden {
			_ = c.transitionLocked(id, entry, sessionPhaseHidden)
		} else {
			_ = c.transitionLocked(id, entry, sessionPhaseLive)
		}
	}
}

func (c *sessionLifecycleCoordinator) transitionTo(id protocol.SessionID, to sessionPhase, idempotent bool) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if to == sessionPhaseClosed {
		entry := c.entries[id]
		if entry == nil {
			if idempotent {
				return nil
			}
			return &illegalSessionTransitionError{sessionID: id, from: sessionPhaseClosed, to: sessionPhaseClosed}
		}
		if entry.tearingDown != nil {
			return &illegalSessionTransitionError{sessionID: id, from: sessionPhaseClosing, to: sessionPhaseClosed}
		}
		if idempotent && entry.phase == sessionPhaseClosed {
			entry.phaseKnown = false
			c.gcLocked(id, entry)
			return nil
		}
		if err := c.transitionLocked(id, entry, sessionPhaseClosed); err != nil {
			return err
		}
		entry.phaseKnown = false
		c.gcLocked(id, entry)
		return nil
	}
	entry := c.entryLocked(id)
	if entry.tearingDown != nil || entry.phase == sessionPhaseClosing {
		c.gcLocked(id, entry)
		return &illegalSessionTransitionError{sessionID: id, from: sessionPhaseClosing, to: to}
	}
	if idempotent && entry.phaseKnown && entry.phase == to {
		return nil
	}
	if err := c.transitionLocked(id, entry, to); err != nil {
		c.gcLocked(id, entry)
		return err
	}
	return nil
}

func (c *sessionLifecycleCoordinator) markLive(id protocol.SessionID) error {
	return c.transitionTo(id, sessionPhaseLive, true)
}

func (c *sessionLifecycleCoordinator) markHidden(id protocol.SessionID) error {
	return c.transitionTo(id, sessionPhaseHidden, true)
}

func (c *sessionLifecycleCoordinator) markRecoverable(id protocol.SessionID) error {
	return c.transitionTo(id, sessionPhaseRecoverable, true)
}

func (c *sessionLifecycleCoordinator) markClosed(id protocol.SessionID) error {
	return c.transitionTo(id, sessionPhaseClosed, true)
}

func (c *sessionLifecycleCoordinator) lock(id protocol.SessionID) *sessionLifecycleLease {
	c.mu.Lock()
	entry := c.entryLocked(id)
	entry.refs++
	c.mu.Unlock()
	entry.gate <- struct{}{}
	return &sessionLifecycleLease{coordinator: c, sessionID: id, entry: entry}
}

func (l *sessionLifecycleLease) unlock() {
	if l == nil {
		return
	}
	l.once.Do(func() {
		<-l.entry.gate
		l.coordinator.mu.Lock()
		l.entry.refs--
		l.coordinator.gcLocked(l.sessionID, l.entry)
		l.coordinator.mu.Unlock()
	})
}

func (c *sessionLifecycleCoordinator) lockMany(ids ...protocol.SessionID) func() {
	ids = slices.Compact(slices.Sorted(slices.Values(ids)))
	leases := make([]*sessionLifecycleLease, 0, len(ids))
	for _, id := range ids {
		if id == "" {
			continue
		}
		leases = append(leases, c.lock(id))
	}
	return func() {
		for _, lease := range slices.Backward(leases) {
			lease.unlock()
		}
	}
}

func (c *sessionLifecycleCoordinator) beginLaunch(parent context.Context, id protocol.SessionID) (context.Context, func(), error) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.closeWaiting > 0 || entry.tearingDown != nil {
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, &illegalSessionTransitionError{sessionID: id, from: sessionPhaseClosing, to: sessionPhaseLaunching}
	}
	if entry.launch != nil {
		from := entry.phase
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, &illegalSessionTransitionError{sessionID: id, from: from, to: sessionPhaseLaunching}
	}
	if err := c.transitionLocked(id, entry, sessionPhaseLaunching); err != nil {
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, err
	}
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{})}
	entry.launch = run
	c.mu.Unlock()
	return ctx, c.endLaunchRun(id, entry, run), nil
}

func (c *sessionLifecycleCoordinator) tryResumeLaunch(parent context.Context, id protocol.SessionID) (context.Context, func(), bool) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.launch != nil || entry.closeWaiting > 0 || entry.tearingDown != nil || entry.phase != sessionPhaseLaunching {
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, false
	}
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{})}
	entry.launch = run
	c.mu.Unlock()
	return ctx, c.endLaunchRun(id, entry, run), true
}

func (c *sessionLifecycleCoordinator) beginAttachedRun(parent context.Context, id protocol.SessionID) (context.Context, func(), error) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.closeWaiting > 0 || entry.tearingDown != nil {
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, fmt.Errorf("session %s is closing", id)
	}
	if entry.launch != nil || (entry.phase != sessionPhaseLive && entry.phase != sessionPhaseHidden) {
		from := entry.phase
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, fmt.Errorf("session %s is %s", id, from)
	}
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{}), attached: true}
	entry.launch = run
	c.mu.Unlock()
	return ctx, c.endLaunchRun(id, entry, run), nil
}

func (c *sessionLifecycleCoordinator) endLaunchRun(id protocol.SessionID, entry *sessionLifecycleEntry, run *launchRun) func() {
	var once sync.Once
	return func() {
		once.Do(func() {
			c.mu.Lock()
			if entry.launch == run {
				entry.launch = nil
				c.gcLocked(id, entry)
			}
			c.mu.Unlock()
			run.cancel()
			close(run.done)
		})
	}
}

func (c *sessionLifecycleCoordinator) launchActive(id protocol.SessionID) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	return entry != nil && entry.launch != nil
}

func (c *sessionLifecycleCoordinator) launchClosing(id protocol.SessionID) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	return entry != nil && entry.launch != nil && entry.launch.closing
}

func (c *sessionLifecycleCoordinator) cancelAndWaitLaunch(id protocol.SessionID) {
	c.mu.Lock()
	var run *launchRun
	if entry := c.entries[id]; entry != nil && entry.launch != nil {
		run = entry.launch
		run.closing = true
	}
	c.mu.Unlock()
	if run == nil {
		return
	}
	run.cancel()
	pausepoint.At(pausepoint.LaunchCloseWaiting)
	<-run.done
}

func (c *sessionLifecycleCoordinator) acquireTeardownLock(id protocol.SessionID) (*sessionLifecycleLease, error) {
	lease := c.lock(id)
	c.mu.Lock()
	entry := c.entries[id]
	var phase sessionPhase
	var hasActiveLaunch bool
	var tearingDown bool
	if entry != nil {
		phase = entry.phase
		hasActiveLaunch = entry.launch != nil && !entry.launch.attached
		tearingDown = entry.tearingDown != nil
	}
	c.mu.Unlock()
	if tearingDown || phase == sessionPhaseClosing {
		lease.unlock()
		return nil, errors.New("session is closing")
	}
	if hasActiveLaunch || phase == sessionPhaseLaunching {
		lease.unlock()
		return nil, errors.New("session is launching")
	}
	return lease, nil
}

func (c *sessionLifecycleCoordinator) acquireClose(id protocol.SessionID, isLaunching func() bool, dropLaunch func()) (*sessionLifecycleLease, bool) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	entry.closeWaiting++
	c.mu.Unlock()
	defer func() {
		c.mu.Lock()
		entry.closeWaiting--
		c.gcLocked(id, entry)
		c.mu.Unlock()
	}()

	for {
		c.cancelAndWaitLaunch(id)
		lease := c.lock(id)
		if c.launchActive(id) {
			lease.unlock()
			continue
		}
		if isLaunching() {
			dropLaunch()
			lease.unlock()
			return nil, true
		}
		return lease, false
	}
}

func (c *sessionLifecycleCoordinator) beginClosing(id protocol.SessionID) (done chan struct{}, already bool, finish func(), err error) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.tearingDown != nil {
		done = entry.tearingDown
		c.mu.Unlock()
		return done, true, nil, nil
	}
	if err := c.transitionLocked(id, entry, sessionPhaseClosing); err != nil {
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, false, nil, err
	}
	var activeLaunch *launchRun
	if entry.launch != nil {
		entry.launch.closing = true
		activeLaunch = entry.launch
	}
	done = make(chan struct{})
	entry.tearingDown = done
	c.mu.Unlock()
	if activeLaunch != nil {
		activeLaunch.cancel()
	}
	var once sync.Once
	return done, false, func() {
		once.Do(func() {
			c.mu.Lock()
			if entry.tearingDown == done {
				entry.tearingDown = nil
				_ = c.transitionLocked(id, entry, sessionPhaseClosed)
				entry.phaseKnown = false
				c.gcLocked(id, entry)
			}
			c.mu.Unlock()
			close(done)
		})
	}, nil
}

func (c *sessionLifecycleCoordinator) teardownInFlight(id protocol.SessionID) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	return entry != nil && entry.tearingDown != nil
}

func (c *sessionLifecycleCoordinator) tearingDownSet() map[protocol.SessionID]bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	var out map[protocol.SessionID]bool
	for id, entry := range c.entries {
		if entry.tearingDown != nil {
			if out == nil {
				out = make(map[protocol.SessionID]bool)
			}
			out[id] = true
		}
	}
	return out
}

func (c *sessionLifecycleCoordinator) launchingSet() map[protocol.SessionID]bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	var out map[protocol.SessionID]bool
	for id, entry := range c.entries {
		if entry.phase == sessionPhaseLaunching || (entry.launch != nil && !entry.launch.attached) {
			if out == nil {
				out = make(map[protocol.SessionID]bool)
			}
			out[id] = true
		}
	}
	return out
}

func (c *sessionLifecycleCoordinator) waitForTeardown(id protocol.SessionID) {
	c.mu.Lock()
	var done chan struct{}
	if entry := c.entries[id]; entry != nil {
		done = entry.tearingDown
	}
	c.mu.Unlock()
	if done != nil {
		<-done
	}
}

func (c *sessionLifecycleCoordinator) beginRelease(id protocol.SessionID) func() {
	c.mu.Lock()
	entry := c.entryLocked(id)
	entry.releasing++
	c.mu.Unlock()
	var once sync.Once
	return func() {
		once.Do(func() {
			c.mu.Lock()
			if entry.releasing > 0 {
				entry.releasing--
			}
			c.gcLocked(id, entry)
			c.mu.Unlock()
		})
	}
}

func (c *sessionLifecycleCoordinator) releaseInFlight(id protocol.SessionID) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry := c.entries[id]
	return entry != nil && entry.releasing > 0
}

func (d *Daemon) hasStoredLaunch(sessionID protocol.SessionID) bool {
	if d.store == nil {
		return false
	}
	_, ok := d.store.SessionLaunch(sessionID)
	return ok
}

func (d *Daemon) seedSessionLifecycles() {
	if d.store == nil {
		return
	}
	launches := d.store.SessionLaunches()
	for _, session := range d.store.List("") {
		var phase sessionPhase
		_, hasLaunch := launches[session.ID]
		switch {
		case hasLaunch:
			phase = sessionPhaseLaunching
		case session.State == protocol.SessionStateRecoverable:
			phase = sessionPhaseRecoverable
		case d.hidden(session.ID):
			phase = sessionPhaseHidden
		default:
			phase = sessionPhaseLive
		}
		d.sessionLifecycles.seedPhase(session.ID, phase)
	}
}

func (d *Daemon) ensureLifecycleSeeded(sessionID protocol.SessionID) {
	if d.store == nil {
		return
	}
	if phase, known := d.sessionLifecycles.phaseOf(sessionID); known || phase == sessionPhaseClosing {
		return
	}
	session := d.store.Get(sessionID)
	if session == nil {
		return
	}
	var phase sessionPhase
	switch {
	case d.hasStoredLaunch(sessionID):
		phase = sessionPhaseLaunching
	case session.State == protocol.SessionStateRecoverable:
		phase = sessionPhaseRecoverable
	case d.hidden(sessionID):
		phase = sessionPhaseHidden
	default:
		phase = sessionPhaseLive
	}
	d.sessionLifecycles.seedPhase(sessionID, phase)
}

func (d *Daemon) syncSessionMonitorLiveness(sessionID protocol.SessionID, recoverable bool) {
	d.ensureLifecycleSeeded(sessionID)
	d.sessionLifecycles.syncMonitorLiveness(sessionID, recoverable, d.hidden(sessionID))
}

func (d *Daemon) markSessionLive(sessionID protocol.SessionID) {
	if err := d.sessionLifecycles.markLive(sessionID); err != nil {
		d.logf("session lifecycle: %v", err)
	}
}

func (d *Daemon) markSessionHidden(sessionID protocol.SessionID) {
	d.ensureLifecycleSeeded(sessionID)
	if err := d.sessionLifecycles.markHidden(sessionID); err != nil {
		d.logf("session lifecycle: %v", err)
	}
}

func (d *Daemon) markSessionRecoverable(sessionID protocol.SessionID) {
	d.ensureLifecycleSeeded(sessionID)
	if err := d.sessionLifecycles.markRecoverable(sessionID); err != nil {
		d.logf("session lifecycle: %v", err)
	}
}

func (d *Daemon) markSessionClosed(sessionID protocol.SessionID) {
	if err := d.sessionLifecycles.markClosed(sessionID); err != nil {
		d.logf("session lifecycle: %v", err)
	}
}

func (d *Daemon) sessionLifecyclePhase(sessionID protocol.SessionID) sessionPhase {
	d.ensureLifecycleSeeded(sessionID)
	phase, _ := d.sessionLifecycles.phaseOf(sessionID)
	if phase == sessionPhaseClosing {
		return sessionPhaseClosing
	}
	if d.store != nil && d.store.Get(sessionID) == nil {
		if phase == sessionPhaseLaunching && d.sessionLifecycles.launchActive(sessionID) {
			return sessionPhaseLaunching
		}
		d.markSessionClosed(sessionID)
		return sessionPhaseClosed
	}
	return phase
}

func (d *Daemon) isSessionLaunching(sessionID protocol.SessionID) bool {
	return d.sessionLifecyclePhase(sessionID) == sessionPhaseLaunching
}

func (d *Daemon) tryResumeSessionLaunch(parent context.Context, sessionID protocol.SessionID) (context.Context, func(), bool) {
	d.ensureLifecycleSeeded(sessionID)
	ctx, end, ok := d.sessionLifecycles.tryResumeLaunch(parent, sessionID)
	if !ok {
		return nil, nil, false
	}
	var once sync.Once
	return ctx, func() {
		once.Do(func() {
			end()
			d.settleLaunchPhaseAfterRun(sessionID)
		})
	}, true
}

func (d *Daemon) settleLaunchPhaseAfterRun(sessionID protocol.SessionID) {
	phase, known := d.sessionLifecycles.phaseOf(sessionID)
	if !known || phase != sessionPhaseLaunching {
		return
	}
	if d.hasStoredLaunch(sessionID) {
		return
	}
	if d.store == nil || d.store.Get(sessionID) == nil {
		d.markSessionClosed(sessionID)
		return
	}
	d.markSessionRecoverable(sessionID)
	if err := d.store.MarkSessionRecoverable(sessionID, time.Now()); err != nil {
		d.logf("session lifecycle: mark recoverable %s: %v", sessionID, err)
	}
	if monitor := d.sessionMonitor(sessionID); monitor != nil {
		monitor.ApplyState(sessionmonitor.Change{State: string(protocol.SessionStateRecoverable), Cause: sessionmonitor.RuntimeLost{}})
		monitor.RecordProcessExit()
	}
}

func (d *Daemon) lockSessionLifecycle(sessionID protocol.SessionID) *sessionLifecycleLease {
	return d.sessionLifecycles.lock(sessionID)
}

func (d *Daemon) lockSessionLifecycles(ids ...protocol.SessionID) func() {
	return d.sessionLifecycles.lockMany(ids...)
}

func (d *Daemon) acquireSessionTeardownLock(sessionID protocol.SessionID) (*sessionLifecycleLease, error) {
	d.ensureLifecycleSeeded(sessionID)
	return d.sessionLifecycles.acquireTeardownLock(sessionID)
}

func (d *Daemon) acquireSessionCloseLock(sessionID protocol.SessionID) (*sessionLifecycleLease, bool) {
	return d.sessionLifecycles.acquireClose(
		sessionID,
		func() bool { return d.isSessionLaunching(sessionID) && d.hasStoredLaunch(sessionID) },
		func() { d.dropLaunchSession(sessionID) },
	)
}

func (d *Daemon) sessionTeardownInFlight(sessionID protocol.SessionID) bool {
	return d.sessionLifecycles.teardownInFlight(sessionID)
}

func (d *Daemon) beginSessionRelease(sessionID protocol.SessionID) func() {
	return d.sessionLifecycles.beginRelease(sessionID)
}

func (d *Daemon) sessionReleaseInFlight(sessionID protocol.SessionID) bool {
	return d.sessionLifecycles.releaseInFlight(sessionID)
}

func (d *Daemon) waitForSessionTeardown(sessionID protocol.SessionID) {
	d.sessionLifecycles.waitForTeardown(sessionID)
}

func (d *Daemon) sessionLivenessFacts(ctx context.Context, session *protocol.Session) sessionLivenessFacts {
	if session == nil {
		return sessionLivenessFacts{}
	}
	facts := sessionLivenessFacts{
		Open:      true,
		Closing:   d.sessionLifecycles.teardownInFlight(session.ID),
		HasLaunch: d.isSessionLaunching(session.ID),
		State:     session.State,
		Kind:      session.Kind,
		Host:      d.sessionHost(session.ID),
	}
	if facts.Closing || facts.HasLaunch {
		return facts
	}
	if view, ok := d.committedSessionView(session.ID); ok {
		facts.HasView = true
		facts.ViewLive = view.Live.V
		if view.State.V.State != "" {
			facts.State = view.State.V.State
		}
	} else if view, ok := d.sessionRuntimeView(session.ID); ok {
		facts.RuntimeLive = view.Live.V
		if view.State.V.State != "" {
			facts.State = view.State.V.State
		}
	}
	if facts.Host != "" || facts.Kind == protocol.SessionKindChat {
		return facts
	}
	live := d.liveTerminals(ctx)
	for _, id := range d.terminalsOf(session.ID) {
		if _, ok := live[id]; ok {
			facts.HasLivePTY = true
			break
		}
	}
	return facts
}

func (d *Daemon) sessionPhase(ctx context.Context, sessionID protocol.SessionID) sessionPhase {
	phase := d.sessionLifecyclePhase(sessionID)
	if phase == sessionPhaseClosing || phase == sessionPhaseLaunching || phase == sessionPhaseClosed {
		return phase
	}
	session := d.store.Get(sessionID)
	if session == nil {
		return sessionPhaseClosed
	}
	facts := d.sessionLivenessFacts(ctx, session)
	var observed sessionPhase
	switch {
	case facts.State == protocol.SessionStateRecoverable:
		observed = sessionPhaseRecoverable
	case (facts.Host != "" || facts.Kind == protocol.SessionKindChat) && !sessionRuntimeLive(facts):
		observed = sessionPhaseRecoverable
	case d.hidden(sessionID):
		observed = sessionPhaseHidden
	case sessionRuntimeLive(facts):
		observed = sessionPhaseLive
	default:
		observed = sessionPhaseRecoverable
	}
	return d.sessionLifecycles.observeRuntimePhase(sessionID, observed)
}
