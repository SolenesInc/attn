package daemon

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"sync"
	"syscall"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
)

type sessionLocks struct {
	mu    sync.Mutex
	locks map[protocol.SessionID]*sessionLockEntry
}

type sessionLockEntry struct {
	lock sync.Mutex
	refs int
}

type sessionLockLease struct {
	table     *sessionLocks
	sessionID protocol.SessionID
	entry     *sessionLockEntry
}

func (l *sessionLockLease) Lock() {
	l.entry.lock.Lock()
}

func (l *sessionLockLease) Unlock() {
	l.entry.lock.Unlock()
	l.table.mu.Lock()
	defer l.table.mu.Unlock()
	l.entry.refs--
	if l.entry.refs == 0 && l.table.locks[l.sessionID] == l.entry {
		delete(l.table.locks, l.sessionID)
	}
}

func (t *sessionLocks) lease(sessionID protocol.SessionID) *sessionLockLease {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.locks == nil {
		t.locks = make(map[protocol.SessionID]*sessionLockEntry)
	}
	entry := t.locks[sessionID]
	if entry == nil {
		entry = &sessionLockEntry{}
		t.locks[sessionID] = entry
	}
	entry.refs++
	return &sessionLockLease{table: t, sessionID: sessionID, entry: entry}
}

type terminalEndLock struct {
	d         *Daemon
	sessionID protocol.SessionID
	unlockFn  func()
}

func (d *Daemon) lockTerminalEnds(sessionID protocol.SessionID) *terminalEndLock {
	lease := d.terminalEndLocks.lease(sessionID)
	lease.Lock()
	return &terminalEndLock{d: d, sessionID: sessionID, unlockFn: lease.Unlock}
}

func (l *terminalEndLock) unlock() {
	l.unlockFn()
}

func (l *terminalEndLock) othersRun(closing ...harness.TerminalID) bool {
	live := l.d.liveTerminals(context.Background())
	for _, id := range l.d.terminals().Of(harness.SessionID(l.sessionID)) {
		if _, running := live[id]; running && !slices.Contains(closing, id) {
			return true
		}
	}
	return false
}

func (l *terminalEndLock) endTerminal(t harness.TerminalID) (last bool) {
	if !l.othersRun(t) {
		return true
	}
	l.d.dropTerminal(t)
	return false
}

func (d *Daemon) closeTerminal(sessionID protocol.SessionID, t harness.TerminalID) (last bool) {
	lifecycle := d.lockSessionLifecycle(sessionID)
	defer lifecycle.unlock()
	ends := d.lockTerminalEnds(sessionID)
	defer ends.unlock()
	if !ends.othersRun(t) {
		return true
	}
	if err := d.killTerminalRuntime(t, syscall.SIGTERM); err != nil && !errors.Is(err, pty.ErrSessionNotFound) {
		d.logf("stopping terminal %s: %v", t, err)
	}
	d.dropTerminal(t)
	return false
}

func (d *Daemon) dropTerminal(t harness.TerminalID) {
	owner, _ := d.shownIn(t)
	d.forgetTerminalTitle(t)
	d.typedCommands.Delete(t)
	d.terminalEvent(t, harness.Dropped{})
	var removed []harness.TerminalID
	if err := d.removePTYSession(t); err != nil {
		d.logf("removing the runtime of terminal %s: %v", t, err)
	} else {
		removed = append(removed, t)
	}
	if d.copiedSession(owner) {
		d.life.Go("reportTerminalExit", func() {
			_, err := Call[struct{}](d.life.Context(), d.router(), protocol.TerminalExitedMessage{Cmd: "terminal_exited", SessionID: owner, Running: d.runningSessionTerminals(owner, removed...)})
			if err != nil {
				d.logf("reporting exit of terminal %s: %v; bridge recovery will reconcile it", t, err)
			}
		})
		return
	}
	d.removeTerminalTile(t)
}

func (d *Daemon) removeTerminalTile(t harness.TerminalID) {
	desktop, removed, err := d.store.RemoveTerminalTile(t)
	if err != nil {
		d.logf("removing the tile of terminal %s: %v", t, err)
	} else if removed {
		d.publishArrangementChanged(desktop.ProfileID)
	}
}

func (d *Daemon) terminalExited(ctx context.Context, msg protocol.TerminalExitedMessage) (struct{}, error) {
	if origin, remote := OriginOf(ctx); remote && d.sessionHost(msg.SessionID) != origin.Host {
		return struct{}{}, fmt.Errorf("session %s does not run on %s", msg.SessionID, origin.Name)
	}
	err := d.reconcileRemoteTerminals(ctx, msg.SessionID, msg.Running)
	pausepoint.Done(pausepoint.TerminalExitReconciled, err)
	return struct{}{}, err
}

func (d *Daemon) reconcileRemoteTerminals(ctx context.Context, session protocol.SessionID, running []harness.TerminalID) error {
	lifecycle := d.lockSessionLifecycle(session)
	defer lifecycle.unlock()
	ends := d.lockTerminalEnds(session)
	defer ends.unlock()
	for _, terminal := range d.terminalsOf(session) {
		if slices.Contains(running, terminal) || len(d.terminalsOf(session)) <= 1 {
			continue
		}
		alive, err := d.outpostTerminalRunning(ctx, terminal)
		if err != nil {
			return err
		}
		if !alive {
			d.dropTerminal(terminal)
		}
	}
	return nil
}

func (d *Daemon) launchedTerminalRunning(ctx context.Context, session protocol.SessionID, terminal harness.TerminalID) (bool, error) {
	if d.sessionHost(session) != "" {
		return d.outpostTerminalRunning(ctx, terminal)
	}
	_, live := d.localLiveTerminals(ctx)[terminal]
	return live, nil
}

func (d *Daemon) outpostTerminalRunning(ctx context.Context, terminal harness.TerminalID) (bool, error) {
	ctx, cancel := context.WithTimeout(ctx, bridge.AnswerWithin)
	defer cancel()
	snapshot, err := Call[protocol.GetScreenSnapshotResultMessage](ctx, d.router(), protocol.GetScreenSnapshotMessage{Cmd: protocol.CmdGetScreenSnapshot, ID: terminal})
	if errors.Is(err, pty.ErrSessionNotFound) {
		return false, nil
	}
	return protocol.Deref(snapshot.Running), err
}

func (d *Daemon) killTerminalRuntime(t harness.TerminalID, sig syscall.Signal) error {
	_, err := Call[struct{}](context.Background(), d.router(), protocol.TerminalKillMessage{Cmd: protocol.CmdTerminalKill, TerminalID: t, Signal: signalName(sig)})
	return err
}

func (d *Daemon) removeTerminalRuntime(ctx context.Context, t harness.TerminalID) error {
	msg := protocol.TerminalRemoveMessage{Cmd: protocol.CmdTerminalRemove, TerminalID: t}
	conn, err := d.router().terminalBridge(t)
	if err != nil {
		return err
	}
	if conn != nil {
		return terminalBridgeError(conn.Call(ctx, bridgeCall, msg, nil))
	}
	_, err = d.removeTerminal(ctx, msg)
	return err
}
