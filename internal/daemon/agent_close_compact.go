package daemon

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	CompactOutcomeTripwireTimer stepclock.Name = "compact-outcome-tripwire"
	compactOutcomeTripwire                     = 10 * time.Minute
)

type compactOutcome struct {
	failed      string
	turnUnknown bool
}

type compactionLedger struct {
	mu      sync.Mutex
	pending map[protocol.SessionID]*pendingCompactClose
}

type pluginCompactTarget struct {
	Plugin, Run, Conversation string
}

type pendingCompactClose struct {
	pluginTarget pluginCompactTarget
	session      protocol.SessionID
	monitor      *sessionmonitor.Monitor
	reason       string
	waiting      []string
	key          string
	retries      int
	placing      bool
	again        bool
	placed       bool
	busy         bool
	outcome      *compactOutcome
	tripwire     stepclock.Timer
}

func (d *Daemon) beginCompactingClose(_ context.Context, msg protocol.CompactingCloseBeginMessage) (struct{}, error) {
	session := msg.SessionID
	monitor := d.sessionMonitor(session)
	if monitor == nil {
		return struct{}{}, fmt.Errorf("session %s: no monitor runs it", session)
	}
	p := &pendingCompactClose{
		session: session,
		monitor: monitor,
		reason:  msg.Reason,
		waiting: msg.Waiting,
		key:     fmt.Sprintf("%s-%s", session, uuid.NewString()),
	}
	l := &d.compactions
	l.mu.Lock()
	if l.pending == nil {
		l.pending = make(map[protocol.SessionID]*pendingCompactClose)
	}
	if current := l.pending[session]; current != nil && current.monitor == monitor {
		l.mu.Unlock()
		d.logf("compacting close: session %s already closes after its compact", session)
		return struct{}{}, nil
	}
	l.pending[session] = p
	p.placing = true
	l.mu.Unlock()
	d.logf("compacting close: session %s closes after this turn, once its conversation is compacted: %s", session, msg.Reason)
	d.placeCompactingClose(p)
	return struct{}{}, nil
}

func (l *compactionLedger) forget(session protocol.SessionID) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if p := l.pending[session]; p != nil {
		l.takeLocked(p)
	}
}

func (d *Daemon) kickCompactingClose(session protocol.SessionID) {
	l := &d.compactions
	l.mu.Lock()
	p := l.pending[session]
	switch {
	case p == nil || p.placed:
		l.mu.Unlock()
		return
	case p.placing:
		p.again = true
		l.mu.Unlock()
		return
	}
	p.placing = true
	l.mu.Unlock()
	if !d.life.Go("compactingClose", func() { d.placeCompactingClose(p) }) {
		l.mu.Lock()
		p.placing = false
		l.mu.Unlock()
	}
}

func (d *Daemon) placeCompactingClose(p *pendingCompactClose) {
	l := &d.compactions
	for {
		if why := d.compactingCloseCanceled(p); why != "" {
			l.mu.Lock()
			l.takeLocked(p)
			l.mu.Unlock()
			d.logf("compacting close: session %s stays open: %s", p.session, why)
			return
		}
		pausepoint.At(pausepoint.CompactingClosePlacing)
		attempt := d.placeDelivery(context.Background(), p.session, p.compact())
		turnEnded := d.turnHasEnded(p.session)
		l.mu.Lock()
		if l.pending[p.session] != p {
			l.mu.Unlock()
			return
		}
		switch attempt.Stage {
		case sessionmonitor.Deferred:
			if p.again {
				p.again = false
				l.mu.Unlock()
				continue
			}
			p.placing = false
			l.mu.Unlock()
			d.logf("compacting close: the compact of session %s waits: %v", p.session, attempt.Err)
			return
		case sessionmonitor.Failed:
			p.placed = true
			if p.outcome == nil {
				p.outcome = &compactOutcome{failed: attempt.Err.Error(), turnUnknown: true}
			}
		case sessionmonitor.Placed:
			p.placed = true
			if p.outcome == nil && !p.busy {
				p.tripwire = d.clock.AfterFunc(CompactOutcomeTripwireTimer, compactOutcomeTripwire, func() {
					d.life.Go("compactOutcomeTripwire", func() { d.compactOutcomeMissing(p) })
				})
			}
		}
		failedMidTurn := p.outcome != nil && p.outcome.turnUnknown && !turnEnded
		if p.busy || failedMidTurn {
			outcome, betweenTurns := p.outcome, p.again
			p.waitForTurnEndLocked()
			l.mu.Unlock()
			if failedMidTurn {
				d.logf("compacting close: the compact of session %s failed before its harness could tell whether the turn had ended, so it waits for the turn's end: %s", p.session, outcome.failed)
			}
			d.reopenCompactingCloseInput(p)
			if betweenTurns {
				d.kickCompactingClose(p.session)
			}
			return
		}
		ready := p.outcome != nil && l.takeLocked(p)
		l.mu.Unlock()
		if ready {
			d.closeAfterCompact(p)
		}
		return
	}
}

func (d *Daemon) turnHasEnded(session protocol.SessionID) bool {
	view, ok := d.sessionRuntimeView(session)
	return ok && sessionmonitor.PromptReady(view.State.V.State, view.State.V.Reason)
}

func (p *pendingCompactClose) waitForTurnEndLocked() {
	p.outcome, p.placed, p.placing, p.again, p.busy = nil, false, false, false, false
	p.pluginTarget = pluginCompactTarget{}
	p.retries++
	if p.tripwire != nil {
		p.tripwire.Stop()
		p.tripwire = nil
	}
}

func (l *compactionLedger) bindPlugin(session protocol.SessionID, input string, target pluginCompactTarget) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	p := l.pending[session]
	if p == nil || p.compact().ID.String() != input {
		return false
	}
	p.pluginTarget = target
	return true
}

func (l *compactionLedger) unbindPlugin(session protocol.SessionID, input string, target pluginCompactTarget) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if p := l.pending[session]; p != nil && p.compact().ID.String() == input && p.pluginTarget == target {
		p.pluginTarget = pluginCompactTarget{}
	}
}

func (l *compactionLedger) pluginMatches(session protocol.SessionID, input string, target pluginCompactTarget) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	p := l.pending[session]
	return p != nil && p.compact().ID.String() == input && p.pluginTarget == target && target.Run != ""
}

func (l *compactionLedger) report(d *Daemon, session protocol.SessionID, delivery string, outcome compactOutcome) {
	l.mu.Lock()
	p := l.pending[session]
	if p == nil || p.outcome != nil || p.compact().ID.String() != delivery {
		l.mu.Unlock()
		return
	}
	p.outcome = &outcome
	ready := p.placed && l.takeLocked(p)
	l.mu.Unlock()
	if ready {
		d.life.Go("compactingClose", func() { d.closeAfterCompact(p) })
	}
}

func (p *pendingCompactClose) compact() sessionmonitor.Delivery {
	return sessionmonitor.CompactInput(fmt.Sprintf("%s-%d", p.key, p.retries))
}

func (l *compactionLedger) retryAfterBusy(d *Daemon, session protocol.SessionID, delivery string, why string) {
	l.mu.Lock()
	p := l.pending[session]
	if p == nil || p.outcome != nil || p.compact().ID.String() != delivery {
		l.mu.Unlock()
		return
	}
	d.logf("compacting close: the compact of session %s met a running turn and waits for its end: %s", session, why)
	if !p.placed {
		p.busy = true
		l.mu.Unlock()
		return
	}
	p.waitForTurnEndLocked()
	l.mu.Unlock()
	d.reopenCompactingCloseInput(p)
}

func (d *Daemon) compactOutcomeMissing(p *pendingCompactClose) {
	l := &d.compactions
	l.mu.Lock()
	if p.outcome != nil || !l.takeLocked(p) {
		l.mu.Unlock()
		return
	}
	p.outcome = &compactOutcome{failed: fmt.Sprintf("compact_outcome_tripwire=%s passed with no outcome", compactOutcomeTripwire)}
	l.mu.Unlock()
	d.closeAfterCompact(p)
}

func (l *compactionLedger) takeLocked(p *pendingCompactClose) bool {
	if l.pending[p.session] != p {
		return false
	}
	delete(l.pending, p.session)
	if p.tripwire != nil {
		p.tripwire.Stop()
	}
	return true
}

func (d *Daemon) reopenCompactingCloseInput(p *pendingCompactClose) {
	p.monitor.ReopenInput()
	d.enqueueHomeReport(protocol.SessionInputReopenedMessage{Cmd: protocol.CmdSessionInputReopened, SessionID: p.session}, nil)
}

func (d *Daemon) compactingCloseCanceled(p *pendingCompactClose) string {
	verdict, err := callHome[protocol.CompactingCloseVerdict](d.life.Context(), d, protocol.CompactingCloseCheckMessage{Cmd: protocol.CmdCompactingCloseCheck, SessionID: p.session, Waiting: p.waiting})
	if err != nil {
		return err.Error()
	}
	if why := protocol.Deref(verdict.StaysOpen); why != "" {
		return why
	}
	return d.compactingCloseCanceledHere(p)
}

func (d *Daemon) compactingCloseCanceledHere(p *pendingCompactClose) string {
	if d.sessionMonitor(p.session) != p.monitor {
		return "the session it was asked in is gone"
	}
	return ""
}

func (d *Daemon) compactingCloseCanceledAtHome(session protocol.SessionID, waiting []string) string {
	if d.store.Get(session) == nil {
		return "the session it was asked in is gone"
	}
	for _, seedID := range waiting {
		if wait, err := d.store.SeedWait(seedID); err != nil || !wait.Open() || wait.Tender != who.Session(session) {
			return fmt.Sprintf("the wait of %s ended after the close was asked", seedID)
		}
	}
	return ""
}

func (d *Daemon) checkCompactingClose(ctx context.Context, msg protocol.CompactingCloseCheckMessage) (protocol.CompactingCloseVerdict, error) {
	if origin, remote := OriginOf(ctx); remote && d.sessionHost(msg.SessionID) != origin.Host {
		return protocol.CompactingCloseVerdict{}, fmt.Errorf("session %s does not run on %s", msg.SessionID, origin.Name)
	}
	return compactingCloseVerdict(d.compactingCloseCanceledAtHome(msg.SessionID, msg.Waiting)), nil
}

func compactingCloseVerdict(staysOpen string) protocol.CompactingCloseVerdict {
	if staysOpen == "" {
		return protocol.CompactingCloseVerdict{}
	}
	return protocol.CompactingCloseVerdict{StaysOpen: &staysOpen}
}

func (d *Daemon) closeAfterCompact(p *pendingCompactClose) {
	why := d.compactingCloseCanceledHere(p)
	if why == "" {
		reason := p.reason
		if p.outcome.failed != "" {
			reason = garden.TrimReason(fmt.Sprintf("%s (the compact did not run: %s)", reason, p.outcome.failed))
		}
		verdict, err := callHome[protocol.CompactingCloseVerdict](d.life.Context(), d, protocol.CompactingCloseFinishMessage{Cmd: protocol.CmdCompactingCloseFinish, SessionID: p.session, Reason: reason, Waiting: p.waiting})
		switch {
		case errors.Is(err, errDaemonStopping):
			return
		case err != nil:
			why = err.Error()
		default:
			why = protocol.Deref(verdict.StaysOpen)
		}
	}
	if why != "" {
		d.logf("compacting close: session %s stays open after its compact: %s", p.session, why)
		d.reopenCompactingCloseInput(p)
	}
}

func (d *Daemon) finishCompactingClose(ctx context.Context, msg protocol.CompactingCloseFinishMessage) (protocol.CompactingCloseVerdict, error) {
	if origin, remote := OriginOf(ctx); remote && d.sessionHost(msg.SessionID) != origin.Host {
		return protocol.CompactingCloseVerdict{}, fmt.Errorf("session %s does not run on %s", msg.SessionID, origin.Name)
	}
	if why := d.compactingCloseCanceledAtHome(msg.SessionID, msg.Waiting); why != "" {
		return compactingCloseVerdict(why), nil
	}
	target := d.store.Get(msg.SessionID)
	pausepoint.At(pausepoint.CompactingCloseFinishing)
	if len(msg.Waiting) > 0 {
		if err := d.unreadWakeRefusal(target, "", nil, nil); err != nil {
			d.tellDeferredCloseStaysOpen(target.ID, err)
			return compactingCloseVerdict(err.Error()), nil
		}
	}
	if err := d.refuseStrandingSelfClose(target.ID); err != nil {
		d.tellDeferredCloseStaysOpen(target.ID, err)
		return compactingCloseVerdict(err.Error()), nil
	}
	if d.on(setting.GardenV2Enabled) {
		if err := d.refuseGrowingSeedsSelfClose(target, ""); err != nil {
			d.tellDeferredCloseStaysOpen(target.ID, err)
			return compactingCloseVerdict(err.Error()), nil
		}
	}
	teardown, err := d.prepareSessionTeardown(target.ID)
	if err != nil {
		return compactingCloseVerdict(fmt.Sprintf("it is still running: %v", err)), nil
	}
	closing, err := d.commitSessionClose(target.ID, store.SessionClose{By: who.Session(target.ID).Actor(), Reason: msg.Reason}, nil, teardown)
	if err != nil {
		return compactingCloseVerdict(fmt.Sprintf("it is still running: %v", err)), nil
	}
	d.logf("agent close: session %s closes itself after its compact: %s", target.ID, msg.Reason)
	d.noteCloseOnTendedSeeds(target, target, protocol.AgentCloseRuleSelf, msg.Reason)
	d.finishSessionClose(target.ID, closing)
	return protocol.CompactingCloseVerdict{}, nil
}

func (d *Daemon) tellDeferredCloseStaysOpen(session protocol.SessionID, refused error) {
	text := fmt.Sprintf("The close that waited for your compact did not happen, so this session stays open: %s", refused.Error())
	if _, err := d.sendToInbox(inbox.Item{To: who.ToSession(session), Kind: inbox.Notice, Text: text}); err != nil {
		d.logf("compacting close: telling %s why it stays open: %v", session, err)
	}
}

func (d *Daemon) receiveSessionInputReopened(_ context.Context, msg protocol.SessionInputReopenedMessage) (struct{}, error) {
	d.kickSessionInboxAddresses(msg.SessionID)
	return struct{}{}, nil
}
