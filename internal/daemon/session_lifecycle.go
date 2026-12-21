package daemon

import (
	"context"
	"slices"
	"sync"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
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

type sessionLivenessFacts struct {
	Open        bool
	Closing     bool
	HasLaunch   bool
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
	if f.Kind == protocol.SessionKindChat {
		return true
	}
	if f.Host != "" {
		if f.HasView {
			return f.ViewLive
		}
		return f.RuntimeLive
	}
	return f.HasLivePTY
}

type sessionLifecycleCoordinator struct {
	mu      sync.Mutex
	entries map[protocol.SessionID]*sessionLifecycleEntry
}

type sessionLifecycleEntry struct {
	gate         chan struct{}
	refs         int
	launch       *launchRun
	closeWaiting int
	tearingDown  chan struct{}
	releasing    int
}

type launchRun struct {
	cancel  context.CancelFunc
	done    chan struct{}
	closing bool
}

type sessionLifecycleLease struct {
	coordinator *sessionLifecycleCoordinator
	sessionID   protocol.SessionID
	entry       *sessionLifecycleEntry
	once        sync.Once
}

func (e *sessionLifecycleEntry) idle() bool {
	return e.refs == 0 && e.launch == nil && e.closeWaiting == 0 && e.tearingDown == nil && e.releasing == 0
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

func (c *sessionLifecycleCoordinator) beginLaunch(parent context.Context, id protocol.SessionID) (context.Context, func()) {
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{})}
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.closeWaiting > 0 || entry.tearingDown != nil {
		run.closing = true
		cancel()
	}
	entry.launch = run
	c.mu.Unlock()
	return ctx, c.endLaunch(id, entry, run)
}

func (c *sessionLifecycleCoordinator) tryBeginLaunch(parent context.Context, id protocol.SessionID) (context.Context, func(), bool) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.launch != nil || entry.closeWaiting > 0 || entry.tearingDown != nil {
		c.gcLocked(id, entry)
		c.mu.Unlock()
		return nil, nil, false
	}
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{})}
	entry.launch = run
	c.mu.Unlock()
	return ctx, c.endLaunch(id, entry, run), true
}

func (c *sessionLifecycleCoordinator) endLaunch(id protocol.SessionID, entry *sessionLifecycleEntry, run *launchRun) func() {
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

func (c *sessionLifecycleCoordinator) acquireClose(id protocol.SessionID, hasLaunch func() bool, dropLaunch func()) (*sessionLifecycleLease, bool) {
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
		if hasLaunch() {
			dropLaunch()
			lease.unlock()
			return nil, true
		}
		return lease, false
	}
}

func (c *sessionLifecycleCoordinator) beginTeardown(id protocol.SessionID) (done chan struct{}, already bool, finish func()) {
	c.mu.Lock()
	entry := c.entryLocked(id)
	if entry.tearingDown != nil {
		done = entry.tearingDown
		c.mu.Unlock()
		return done, true, nil
	}
	done = make(chan struct{})
	entry.tearingDown = done
	c.mu.Unlock()
	var once sync.Once
	return done, false, func() {
		once.Do(func() {
			c.mu.Lock()
			if entry.tearingDown == done {
				entry.tearingDown = nil
				c.gcLocked(id, entry)
			}
			c.mu.Unlock()
			close(done)
		})
	}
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

func (d *Daemon) lockSessionLifecycle(sessionID protocol.SessionID) *sessionLifecycleLease {
	return d.sessionLifecycles.lock(sessionID)
}

func (d *Daemon) lockSessionLifecycles(ids ...protocol.SessionID) func() {
	return d.sessionLifecycles.lockMany(ids...)
}

func (d *Daemon) acquireSessionCloseLock(sessionID protocol.SessionID) (*sessionLifecycleLease, bool) {
	return d.sessionLifecycles.acquireClose(
		sessionID,
		func() bool { return d.hasLaunch(sessionID) },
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
		HasLaunch: d.hasLaunch(session.ID),
		Kind:      session.Kind,
		Host:      d.sessionHost(session.ID),
	}
	if facts.Closing || facts.HasLaunch || facts.Kind == protocol.SessionKindChat {
		return facts
	}
	if facts.Host != "" {
		if view, ok := d.committedSessionView(session.ID); ok {
			facts.HasView = true
			facts.ViewLive = view.Live.V
		} else {
			facts.RuntimeLive = d.store.SessionRuntimeRecords(session.ID).Live
		}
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
	if d.sessionLifecycles.teardownInFlight(sessionID) {
		return sessionPhaseClosing
	}
	session := d.store.Get(sessionID)
	if session == nil {
		return sessionPhaseClosed
	}
	if d.hasLaunch(sessionID) {
		return sessionPhaseLaunching
	}
	if d.hidden(sessionID) {
		return sessionPhaseHidden
	}
	if sessionRuntimeLive(d.sessionLivenessFacts(ctx, session)) {
		return sessionPhaseLive
	}
	return sessionPhaseRecoverable
}
