package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	AttentionStopTimer     stepclock.Name = "attention_stop"
	AttentionElapsedTimer  stepclock.Name = "attention_elapsed"
	AttentionFollowUpTimer stepclock.Name = "attention_follow_up"

	// Rings start 606 of 708 runs after a quiet stop, at a median of 2 to 10 min; a 15 min wait cuts verdicts
	// from 146 to 65 a day on ai-sandbox (quiet-stop-report.md on s-95qsxv).
	attentionStopWait = 15 * time.Minute
	// D8 on s-4kr3bn sets the window.
	attentionFollowUpWindow = 30 * time.Minute
)

// Of 1,923 background waits, 149 were notified after 20 min or more, 39 after 60 min and 8 after 4 h
// (stuck_working.md on s-45t02j).
var attentionElapsedSteps = []struct {
	after      time.Duration
	checkpoint attention.Checkpoint
}{
	{20 * time.Minute, attention.CheckpointElapsed20m},
	{time.Hour, attention.CheckpointElapsed60m},
	{4 * time.Hour, attention.CheckpointElapsed4h},
}

const (
	followUpTyped   = "typed"
	followUpSettled = "settled"
	followUpClosed  = "closed"
	followUpNothing = "nothing"
	followUpUnknown = "unknown"
)

var attentionFactChanges = bus.Filter{
	"garden.seed.harvested", "garden.seed.withered", "garden.seed.parked", "garden.seed.replanted", "garden.seed.tended",
	FactSeedWaitViewChanged, FactSessionClosed,
}

type attentionCheckpoints struct {
	mu              sync.Mutex
	judging         map[protocol.SessionID]chan struct{}
	lastFactAt      time.Time
	unsubscribe     func()
	stops           map[protocol.SessionID]stepclock.Timer
	elapsed         map[protocol.SessionID]elapsedCheckpoint
	judged          map[protocol.SessionID]judgedFacts
	surfaced        map[protocol.SessionID]surfacedTurn
	followUps       map[protocol.SessionID][]*attentionFollowUp
	startedAt       time.Time
	loaded          bool
	startedOutposts map[string]bool
	checkingOutpost map[string]*bridgeSession
	deferred        map[protocol.SessionID]attention.Checkpoint
	waits           map[protocol.SessionID]*supervisedWait
	dispatcherAsks  map[protocol.SessionID]*dispatcherNotice
	finished        map[protocol.SessionID]*finishedAgent
}

type elapsedCheckpoint struct {
	timer  stepclock.Timer
	due    time.Time
	silent time.Time
}

type judgedFacts struct {
	key      string
	stop     time.Time
	subjects []string
	failure  attention.Failure
	verdict  protocol.SessionAttention
}

func judgedFrom(entry attention.LogEntry) judgedFacts {
	return judgedFacts{key: entry.Key, stop: entry.Stop, subjects: entry.Subjects, failure: entry.Failure, verdict: sessionAttention(entry, entry.At)}
}

func (j judgedFacts) judgedStop(checkpoint attention.Checkpoint, view sessionmonitor.View) bool {
	return checkpoint == attention.CheckpointDaemonStart && !j.stop.IsZero() && j.stop.Equal(view.LastModelRequestAt.V)
}

func (j judgedFacts) suppresses(checkpoint attention.Checkpoint, view sessionmonitor.View, facts attention.Facts, key string, supervisorOn bool) bool {
	if supervisorOn && j.verdict.Decider == attention.DeciderNone && j.failure == attention.FailureSupervisorOff {
		return false
	}
	if attention.HasOpenAsk(facts) && (j.key != key || j.verdict.Verdict != string(attention.Open)) {
		return false
	}
	if j.verdict.Decider == "rule:wake_registered" && attention.Rules(facts).Decider != "rule:wake_registered" {
		return false
	}
	return j.key == key || j.judgedStop(checkpoint, view)
}

func (a *attentionCheckpoints) beginJudging(ctx context.Context, session protocol.SessionID) (func(), bool) {
	for {
		if ctx.Err() != nil {
			return nil, false
		}
		a.mu.Lock()
		wait := a.judging[session]
		if wait == nil {
			done := make(chan struct{})
			if a.judging == nil {
				a.judging = map[protocol.SessionID]chan struct{}{}
			}
			a.judging[session] = done
			a.mu.Unlock()
			return func() {
				a.mu.Lock()
				delete(a.judging, session)
				a.mu.Unlock()
				close(done)
			}, true
		}
		a.mu.Unlock()
		select {
		case <-wait:
		case <-ctx.Done():
			return nil, false
		}
	}
}

type attentionFollowUp struct {
	verdictAt  time.Time
	checkpoint attention.Checkpoint
	verdict    attention.Verdict
	timer      stepclock.Timer
}

type attentionVerdictProps struct {
	Checkpoint attention.Checkpoint        `json:"checkpoint"`
	Verdict    attention.Kind              `json:"verdict"`
	Decider    string                      `json:"decider"`
	Label      attention.Label             `json:"label,omitempty"`
	Failure    attention.Failure           `json:"failure,omitempty"`
	Fallback   attention.Failure           `json:"fallback,omitempty"`
	LatencyMs  int64                       `json:"latency_ms"`
	FollowUp   string                      `json:"follow_up"`
	TokensIn   *int                        `json:"tokens_in,omitempty"`
	TokensOut  *int                        `json:"tokens_out,omitempty"`
	USD        *float64                    `json:"usd,omitempty"`
	USDSource  protocol.ModelCallUsdSource `json:"usd_source,omitempty"`
}

func (d *Daemon) subscribeAttentionFacts() {
	d.home.attention.unsubscribe = d.eventBus.Subscribe(attentionFactChanges, d.attentionFactChanged)
}

func (d *Daemon) unsubscribeAttentionFacts() {
	if d.home.attention.unsubscribe != nil {
		d.home.attention.unsubscribe()
		d.home.attention.unsubscribe = nil
	}
}

func (d *Daemon) attentionWatches(session *protocol.Session) bool {
	if session == nil || session.Agent == protocol.AgentShellValue || d.monitors().copied(session.ID) || !d.home.Active() {
		return false
	}
	policy := d.monitors().monitor(session.ID).Policy()
	return !policy.CrewBound && !policy.Bot && !policy.Routine
}

func (d *Daemon) stoppedWithNoTurn(view sessionmonitor.View) bool {
	turn := view.Turn.V
	return restingAt(view.State.V.State) && !turn.OpenedAt.After(turn.SettledAt) && !d.snoozing(turn.SnoozedUntil)
}

func userSettledTurn(before, after sessionmonitor.TurnStamps) bool {
	owedBefore, owedAfter := before.OpenedAt.After(before.SettledAt), after.OpenedAt.After(after.SettledAt)
	return owedBefore && !owedAfter && !after.AgentAt.Equal(after.SettledAt) && after.SnoozedUntil.IsZero()
}

func waitsOnBackground(view sessionmonitor.View) bool {
	return len(view.BackgroundTasks.V) > 0 || view.State.V.Reason == string(sessionstate.ReasonBackgroundParked)
}

func elapsedCheckpointsApply(view sessionmonitor.View, signals harness.Signals) bool {
	return waitsOnBackground(view) || signals.ReportsSteps && view.State.V.State == protocol.SessionStateWorking
}

func lastHeardFrom(view sessionmonitor.View) time.Time {
	return latest(view.LastModelRequestAt.V, view.LastStepAt.V)
}

func elapsedSince(view sessionmonitor.View) time.Time {
	if heard := lastHeardFrom(view); !heard.IsZero() {
		return heard
	}
	return view.State.V.Since
}

func userRunOccurred(previous, view sessionmonitor.View) bool {
	return (view.UserRun.V && !previous.UserRun.V) || view.LastUserRunAt.V.After(previous.LastUserRunAt.V)
}

func (d *Daemon) observeAttention(session protocol.SessionID, previous, view sessionmonitor.View) func() {
	record := d.store.Get(session)
	state, before := view.State.V, previous.State.V
	if !d.attentionWatches(record) {
		if record != nil && d.home.Active() && state.Sequence != before.Sequence {
			d.observeUnwatchedAttention(session, record, view)
		}
		return nil
	}
	userRan := userRunOccurred(previous, view)
	if (state.Sequence != before.Sequence && state.State == protocol.SessionStateWorking && before.State != protocol.SessionStateWorking || userRan) && !view.NotificationRun.V {
		d.endFinished(session)
	}
	turnClosed := previous.Turn.V.OpenedAt.After(previous.Turn.V.SettledAt) &&
		!view.Turn.V.OpenedAt.After(view.Turn.V.SettledAt) &&
		!d.snoozing(view.Turn.V.SnoozedUntil)
	if state.Sequence != before.Sequence {
		d.clearDeferredNonElapsed(session)
		d.armAttentionStop(session, view)
	} else if turnClosed {
		if d.hasUnansweredAsks(session) {
			d.clearDeferredNonElapsed(session)
			d.armAttentionStopAfter(session, view, attentionStopWait, true)
		} else if restingAt(state.State) {
			d.recheckQuietWatchersOfSession(session, "")
		}
	}
	if userRan {
		d.resolveAttentionFollowUps(session, followUpTyped)
	}
	if userSettledTurn(previous.Turn.V, view.Turn.V) {
		d.resolveAttentionFollowUps(session, followUpSettled)
	}
	afterWait := d.observeWait(session, previous, view)
	d.observeFinished(session, previous, view)
	d.armAttentionElapsed(session, record.Agent, view)
	return afterWait
}

func (d *Daemon) armAttentionStop(session protocol.SessionID, view sessionmonitor.View) {
	d.armAttentionStopAfter(session, view, attentionStopWait, false)
}

func (d *Daemon) armAttentionStopAfter(session protocol.SessionID, view sessionmonitor.View, wait time.Duration, requireOpenAsk bool) {
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	if timer := a.stops[session]; timer != nil {
		timer.Stop()
		delete(a.stops, session)
	}
	if !d.stoppedWithNoTurn(view) {
		return
	}
	stopped := view.State.V.Sequence
	if a.stops == nil {
		a.stops = map[protocol.SessionID]stepclock.Timer{}
	}
	a.stops[session] = d.clock.AfterFunc(AttentionStopTimer, wait, func() {
		d.life.Do("attentionStop", func() {
			a.mu.Lock()
			delete(a.stops, session)
			a.mu.Unlock()
			current, _ := d.sessionRuntimeView(session)
			if current.State.V.Sequence == stopped && d.stoppedWithNoTurn(current) && (!requireOpenAsk || d.hasUnansweredAsks(session)) {
				d.attentionCheckpoint(session, attention.CheckpointStop)
			}
		})
	})
}

func (d *Daemon) armAttentionElapsed(session protocol.SessionID, agent protocol.SessionAgent, view sessionmonitor.View) {
	if !d.home.Active() {
		return
	}
	signals := d.signalsOf(agent, d.kindOf(session))
	silent := elapsedSince(view)
	now := d.clock.Wall()
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	since := silent
	if wait := a.waits[session]; wait != nil {
		since = wait.since
	}
	hold := a.startedAt.Add(attentionNoticeHoldAtStart)
	passed := now
	if now.Before(hold) {
		passed = a.startedAt
	}
	step := slices.IndexFunc(attentionElapsedSteps, func(s struct {
		after      time.Duration
		checkpoint attention.Checkpoint
	}) bool {
		return since.Add(s.after).After(passed)
	})
	var due time.Time
	if step >= 0 {
		due = latest(since.Add(attentionElapsedSteps[step].after), hold)
	}
	armed, ok := a.elapsed[session]
	dueAlready := !armed.due.After(now)
	if ok && (dueAlready || armed.due.Equal(due)) && armed.silent.Equal(silent) && elapsedCheckpointsApply(view, signals) {
		return
	}
	if ok {
		armed.timer.Stop()
		delete(a.elapsed, session)
	}
	if step < 0 || !elapsedCheckpointsApply(view, signals) {
		return
	}
	checkpoint := attentionElapsedSteps[step].checkpoint
	if a.elapsed == nil {
		a.elapsed = map[protocol.SessionID]elapsedCheckpoint{}
	}
	timer := d.clock.AfterFuncAt(AttentionElapsedTimer, due, func() {
		d.life.Do("attentionElapsed", func() {
			a.mu.Lock()
			if armed := a.elapsed[session]; armed.due.Equal(due) && armed.silent.Equal(silent) {
				delete(a.elapsed, session)
			}
			a.mu.Unlock()
			if !d.home.Active() {
				return
			}
			current, _ := d.sessionRuntimeView(session)
			for elapsedCheckpointsApply(current, signals) && elapsedSince(current).Equal(silent) {
				overtaken := d.attentionCheckpoint(session, checkpoint)
				current, _ = d.sessionRuntimeView(session)
				if !overtaken {
					break
				}
			}
			d.armAttentionElapsed(session, agent, current)
		})
	})
	a.elapsed[session] = elapsedCheckpoint{timer: timer, due: due, silent: silent}
}

func (d *Daemon) attentionFactChanged(event bus.Event) {
	if !d.home.Active() {
		return
	}
	if event.Name == FactSessionClosed {
		d.forgetAttention(protocol.SessionID(event.Subject))
	}
	a := &d.home.attention
	a.mu.Lock()
	var touched []protocol.SessionID
	for session, judged := range a.judged {
		if slices.Contains(judged.subjects, event.Subject) && a.stops[session] == nil {
			touched = append(touched, session)
		}
	}
	a.mu.Unlock()
	if len(touched) == 0 {
		return
	}
	d.spawnHeld("attentionFactChange", func(homeCtx context.Context) {
		for _, session := range touched {
			if homeCtx.Err() != nil {
				return
			}
			if view, _ := d.sessionRuntimeView(session); d.stoppedWithNoTurn(view) {
				d.attentionCheckpoint(session, attention.CheckpointFactChange)
			}
		}
	})
}

func (d *Daemon) forgetAttention(session protocol.SessionID) {
	d.resolveAttentionFollowUps(session, followUpClosed)
	d.forgetFinished(session)
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	if timer := a.stops[session]; timer != nil {
		timer.Stop()
	}
	if armed, ok := a.elapsed[session]; ok {
		armed.timer.Stop()
	}
	if wait := a.waits[session]; wait != nil {
		a.endWaitLocked(session, wait)
	}
	if asked := a.dispatcherAsks[session]; asked != nil {
		asked.stopTimer()
	}
	delete(a.dispatcherAsks, session)
	delete(a.stops, session)
	delete(a.elapsed, session)
	delete(a.deferred, session)
	delete(a.judged, session)
	delete(a.surfaced, session)
	delete(a.followUps, session)
}

func (d *Daemon) pauseAttentionCheckpoints() {
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	for id, stop := range a.stops {
		if stop != nil {
			stop.Stop()
		}
		delete(a.stops, id)
	}
	for id, elapsed := range a.elapsed {
		if elapsed.timer != nil {
			elapsed.timer.Stop()
		}
		delete(a.elapsed, id)
	}
	for id, wait := range a.waits {
		if wait != nil {
			a.endWaitLocked(id, wait)
		}
	}
	for id, asked := range a.dispatcherAsks {
		if asked != nil {
			asked.stopTimer()
		}
		delete(a.dispatcherAsks, id)
	}
	for id, pending := range a.followUps {
		for _, f := range pending {
			if f != nil && f.timer != nil {
				f.timer.Stop()
			}
		}
		delete(a.followUps, id)
	}
	for id, agent := range a.finished {
		if agent != nil {
			agent.stopDeadline()
		}
		delete(a.finished, id)
	}
	a.loaded = false
	clear(a.startedOutposts)
	clear(a.checkingOutpost)
	clear(a.deferred)
	clear(a.judged)
	clear(a.surfaced)
}

func (d *Daemon) attentionSupervisorSettingChanged(enabled bool) {
	if !d.home.Active() {
		return
	}
	a := &d.home.attention
	a.mu.Lock()
	var marked []protocol.SessionID
	for session, agent := range a.finished {
		if agent != nil && agent.mark != nil {
			marked = append(marked, session)
		}
	}
	var skipped []protocol.SessionID
	if enabled {
		for session, judged := range a.judged {
			if judged.verdict.Decider == attention.DeciderNone && judged.failure == attention.FailureSupervisorOff {
				skipped = append(skipped, session)
			}
		}
	}
	a.mu.Unlock()
	facts := make([]bus.Event, len(marked))
	for i, session := range marked {
		facts[i] = d.sessionStateChangedEvent(session)
	}
	d.publishFacts(facts)
	if !enabled {
		return
	}
	for _, id := range skipped {
		if !d.attentionWatches(d.store.Get(id)) {
			continue
		}
		view, _ := d.sessionRuntimeView(id)
		if !d.stoppedWithNoTurn(view) {
			continue
		}
		d.spawnHeld("attentionSupervisorEnabled", func(context.Context) {
			d.attentionCheckpoint(id, attention.CheckpointStop)
		})
	}
}

func (d *Daemon) attentionHostReady(record *protocol.Session) bool {
	if record == nil {
		return false
	}
	host := protocol.Deref(record.Host)
	if host == "" {
		return true
	}
	session, _, err := d.outpostSessionFor(host)
	return err == nil && session.Recovered()
}

func outpostAttentionUnavailable(host string, err error) bool {
	if err == nil || host == "" {
		return false
	}
	if _, unreachable := errors.AsType[*outpostUnreachableError](err); unreachable {
		return true
	}
	return !bridgeAnswered(err)
}

func (d *Daemon) deferAttention(session protocol.SessionID, checkpoint attention.Checkpoint) {
	a := &d.home.attention
	a.mu.Lock()
	if a.loaded && d.store.Get(session) != nil {
		if a.deferred == nil {
			a.deferred = map[protocol.SessionID]attention.Checkpoint{}
		}
		a.deferred[session] = checkpoint
	}
	a.mu.Unlock()
}

func (d *Daemon) clearDeferred(session protocol.SessionID, checkpoint attention.Checkpoint) {
	a := &d.home.attention
	a.mu.Lock()
	if cp, ok := a.deferred[session]; ok && (cp == checkpoint || (!checkpoint.Elapsed() && !cp.Elapsed())) {
		delete(a.deferred, session)
	}
	a.mu.Unlock()
}

func (d *Daemon) clearDeferredNonElapsed(session protocol.SessionID) {
	a := &d.home.attention
	a.mu.Lock()
	if cp, ok := a.deferred[session]; ok && !cp.Elapsed() {
		delete(a.deferred, session)
	}
	a.mu.Unlock()
}

type deferredAttention struct {
	session    protocol.SessionID
	checkpoint attention.Checkpoint
}

func (d *Daemon) takeDeferredAttention(host string) []deferredAttention {
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	var due []deferredAttention
	for session, checkpoint := range a.deferred {
		record := d.store.Get(session)
		if record == nil {
			delete(a.deferred, session)
			continue
		}
		if protocol.Deref(record.Host) != host {
			continue
		}
		due = append(due, deferredAttention{session: session, checkpoint: checkpoint})
		delete(a.deferred, session)
	}
	return due
}

func (d *Daemon) startAttentionCheckpoints(homeCtx context.Context) {
	if homeCtx == nil || homeCtx.Err() != nil {
		return
	}
	d.home.attention.mu.Lock()
	if homeCtx.Err() != nil {
		d.home.attention.mu.Unlock()
		return
	}
	d.home.attention.startedAt = d.clock.Wall()
	d.home.attention.mu.Unlock()
	if !d.loadAttentionLog(homeCtx) {
		return
	}
	d.home.attention.mu.Lock()
	if homeCtx.Err() != nil {
		d.home.attention.mu.Unlock()
		return
	}
	d.home.attention.loaded = true
	d.home.attention.mu.Unlock()
	d.spawnHeld("attentionDaemonStart", func(ctx context.Context) {
		if homeCtx.Err() != nil || ctx.Err() != nil {
			return
		}
		now := d.clock.Wall()
		for _, session := range d.store.List("") {
			if homeCtx.Err() != nil || ctx.Err() != nil {
				return
			}
			if protocol.Deref(session.Host) != "" {
				continue
			}
			d.resumeSessionAttention(session, now, attention.CheckpointDaemonStart)
		}
		outposts, err := d.store.ListOutposts()
		if err != nil {
			d.logf("attention: list outposts at start: %v", err)
			return
		}
		for _, row := range outposts {
			if homeCtx.Err() != nil || ctx.Err() != nil {
				return
			}
			if bs, _, err := d.outpostSessionFor(row.ID); err == nil && bs.Recovered() {
				d.checkOutpostAttention(homeCtx, row.ID, bs)
			}
		}
	})
}

func (d *Daemon) checkOutpostAttention(homeCtx context.Context, host string, session *bridgeSession) {
	if homeCtx == nil || homeCtx.Err() != nil || host == "" || !session.Active() || !session.Recovered() {
		return
	}
	a := &d.home.attention
	a.mu.Lock()
	if !a.loaded || a.checkingOutpost[host] == session {
		a.mu.Unlock()
		return
	}
	first := !a.startedOutposts[host]
	if a.checkingOutpost == nil {
		a.checkingOutpost = map[string]*bridgeSession{}
	}
	a.checkingOutpost[host] = session
	a.mu.Unlock()
	now := d.clock.Wall()
	if first {
		for _, record := range d.store.List("") {
			if homeCtx.Err() != nil || !session.Active() {
				return
			}
			if protocol.Deref(record.Host) != host {
				continue
			}
			d.resumeSessionAttention(record, now, attention.CheckpointDaemonStart)
		}
		if homeCtx.Err() != nil || !session.Active() {
			return
		}
		a.mu.Lock()
		if a.loaded && a.checkingOutpost[host] == session {
			if a.startedOutposts == nil {
				a.startedOutposts = map[string]bool{}
			}
			a.startedOutposts[host] = true
		}
		a.mu.Unlock()
	} else {
		for _, record := range d.store.List("") {
			if homeCtx.Err() != nil || !session.Active() {
				return
			}
			if protocol.Deref(record.Host) != host || !d.attentionWatches(record) {
				continue
			}
			view, _ := d.sessionRuntimeView(record.ID)
			d.resumeWait(record.ID, view)
			d.resumeDispatcherNotice(record.ID)
			d.resumeFinished(record.ID, view)
		}
	}
	for _, item := range d.takeDeferredAttention(host) {
		if homeCtx.Err() != nil || !session.Active() {
			d.deferAttention(item.session, item.checkpoint)
			continue
		}
		d.attentionCheckpoint(item.session, item.checkpoint)
	}
}

func (d *Daemon) resumeSessionAttention(session *protocol.Session, now time.Time, checkpoint attention.Checkpoint) {
	if !d.attentionWatches(session) {
		return
	}
	view, _ := d.sessionRuntimeView(session.ID)
	d.resumeWait(session.ID, view)
	d.resumeDispatcherNotice(session.ID)
	d.resumeFinished(session.ID, view)
	d.armAttentionElapsed(session.ID, session.Agent, view)
	if !d.stoppedWithNoTurn(view) {
		return
	}
	since := view.State.V.Since
	reopenAsk := false
	if d.hasUnansweredAsks(session.ID) && view.Turn.V.SettledAt.After(since) {
		since = view.Turn.V.SettledAt
		reopenAsk = true
	}
	if remaining := attentionStopWait - now.Sub(since); remaining > 0 {
		d.armAttentionStopAfter(session.ID, view, remaining, reopenAsk)
		return
	}
	d.attentionCheckpoint(session.ID, checkpoint)
}

func (d *Daemon) attentionCheckpoint(session protocol.SessionID, checkpoint attention.Checkpoint) (overtaken bool) {
	ctx, ok := d.home.Context()
	if !ok || !d.attentionWatches(d.store.Get(session)) {
		return false
	}
	a := &d.home.attention
	release, ok := a.beginJudging(ctx, session)
	if !ok {
		return false
	}
	defer release()
	record := d.store.Get(session)
	if !d.attentionWatches(record) {
		return false
	}
	now := d.clock.Wall()
	view, hasView := d.sessionRuntimeView(session)
	if !checkpoint.Elapsed() && !d.stoppedWithNoTurn(view) {
		return false
	}
	if !d.attentionHostReady(record) {
		d.deferAttention(session, checkpoint)
		return false
	}
	facts, readErr := d.readAttentionFacts(ctx, record, view, hasView, now)
	if outpostAttentionUnavailable(protocol.Deref(record.Host), readErr) {
		d.deferAttention(session, checkpoint)
		return false
	}
	facts.Checkpoint = checkpoint
	if checkpoint == attention.CheckpointDaemonStart && !a.lastFactAt.IsZero() {
		a.mu.Lock()
		downUntil := a.startedAt
		a.mu.Unlock()
		if downUntil.IsZero() {
			downUntil = now
		}
		facts.DaemonDownFor = protocol.Ptr(attention.AgeOf(a.lastFactAt, downUntil))
	}
	key := attentionKey(facts, view)
	a.mu.Lock()
	judged := a.judged[session]
	a.mu.Unlock()
	if judged.suppresses(checkpoint, view, facts, key, d.on(setting.AttentionSupervisor)) {
		d.clearDeferred(session, checkpoint)
		return false
	}
	verdict := d.attentionSupervisor(session, record.Agent).Judge(ctx, facts)
	if ctx.Err() != nil {
		return false
	}
	currentRecord := d.store.Get(session)
	if !d.attentionWatches(currentRecord) {
		return false
	}
	currentView, _ := d.sessionRuntimeView(session)
	if attentionViewChanged(view, currentView) {
		return true
	}
	if !d.attentionHostReady(currentRecord) {
		d.deferAttention(session, checkpoint)
		return false
	}
	entry := attentionVerdictEntry(session, now, facts, key, stopJudgedBy(checkpoint, view), verdict)
	acted, notified := d.actOnAttentionVerdict(entry, facts, verdict)
	if !acted {
		d.deferAttention(session, checkpoint)
		return false
	}
	d.clearDeferred(session, checkpoint)
	if restingAt(currentView.State.V.State) && !attention.ClosesAgent(entry.Decider) && entry.Decider != "rule:wake_registered" {
		d.recheckQuietWatchers(session, facts, notified)
	}
	return false
}

func (d *Daemon) observeUnwatchedAttention(session protocol.SessionID, record *protocol.Session, view sessionmonitor.View) {
	a := &d.home.attention
	a.mu.Lock()
	if timer := a.stops[session]; timer != nil {
		timer.Stop()
		delete(a.stops, session)
	}
	hasQuiet := a.hasQuietWatcherLocked(session)
	a.mu.Unlock()
	if !hasQuiet || !restingAt(view.State.V.State) {
		return
	}
	if len(d.quietWatchersFor(session, d.sessionAttentionSubjects(record), "")) == 0 {
		return
	}
	stopped := view.State.V.Sequence
	a.mu.Lock()
	if timer := a.stops[session]; timer != nil {
		timer.Stop()
	}
	if a.stops == nil {
		a.stops = map[protocol.SessionID]stepclock.Timer{}
	}
	a.stops[session] = d.clock.AfterFunc(AttentionStopTimer, attentionStopWait, func() {
		d.life.Do("attentionUnwatchedStop", func() {
			a.mu.Lock()
			delete(a.stops, session)
			a.mu.Unlock()
			current, _ := d.sessionRuntimeView(session)
			if current.State.V.Sequence == stopped && restingAt(current.State.V.State) {
				d.recheckQuietWatchersOfSession(session, "")
			}
		})
	})
	a.mu.Unlock()
}

func (a *attentionCheckpoints) hasQuietWatcherLocked(except protocol.SessionID) bool {
	for watcher, judged := range a.judged {
		if watcher != except && a.stops[watcher] == nil && judged.verdict.Verdict == string(attention.Quiet) {
			return true
		}
	}
	return false
}

func (d *Daemon) sessionAttentionSubjects(record *protocol.Session) []string {
	subjects := []string{string(record.ID)}
	for _, id := range d.attentionTendedSeeds(record) {
		if id != "" {
			subjects = append(subjects, id)
		}
	}
	return subjects
}

func (d *Daemon) quietWatchersFor(session protocol.SessionID, subjects []string, skip protocol.SessionID) []protocol.SessionID {
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	var touched []protocol.SessionID
	for watcher, judged := range a.judged {
		if watcher == session || watcher == skip || a.stops[watcher] != nil || judged.verdict.Verdict != string(attention.Quiet) {
			continue
		}
		if slices.ContainsFunc(subjects, func(s string) bool { return slices.Contains(judged.subjects, s) }) {
			touched = append(touched, watcher)
		}
	}
	return touched
}

func (d *Daemon) recheckQuietWatchersOfSession(session protocol.SessionID, skip protocol.SessionID) {
	if !d.home.Active() {
		return
	}
	record := d.store.Get(session)
	if record == nil {
		return
	}
	a := &d.home.attention
	a.mu.Lock()
	hasQuiet := a.hasQuietWatcherLocked(session)
	a.mu.Unlock()
	if !hasQuiet {
		return
	}
	d.spawnQuietWatcherRecheck(d.quietWatchersFor(session, d.sessionAttentionSubjects(record), skip))
}

func (d *Daemon) recheckQuietWatchers(session protocol.SessionID, facts attention.Facts, skip protocol.SessionID) {
	if !d.home.Active() {
		return
	}
	subjects := []string{string(session)}
	if facts.Stake != nil && facts.Stake.ID != "" {
		subjects = append(subjects, facts.Stake.ID)
	}
	for _, seed := range facts.Tended {
		if seed.ID != "" {
			subjects = append(subjects, seed.ID)
		}
	}
	d.spawnQuietWatcherRecheck(d.quietWatchersFor(session, subjects, skip))
}

func (d *Daemon) spawnQuietWatcherRecheck(touched []protocol.SessionID) {
	if len(touched) == 0 {
		return
	}
	d.spawnHeld("attentionWatchers", func(homeCtx context.Context) {
		for _, watcher := range touched {
			if homeCtx.Err() != nil {
				return
			}
			if view, _ := d.sessionRuntimeView(watcher); d.stoppedWithNoTurn(view) {
				d.attentionCheckpoint(watcher, attention.CheckpointFactChange)
			}
		}
	})
}

func attentionViewChanged(before, after sessionmonitor.View) bool {
	if before.State.V.State != after.State.V.State ||
		before.State.V.Sequence != after.State.V.Sequence ||
		before.Run.V != after.Run.V ||
		!before.LastModelRequestAt.V.Equal(after.LastModelRequestAt.V) ||
		!before.LastStepAt.V.Equal(after.LastStepAt.V) ||
		waitResting(before) != waitResting(after) ||
		waitsOnBackground(before) != waitsOnBackground(after) {
		return true
	}
	bt, at := before.Turn.V, after.Turn.V
	return !bt.OpenedAt.Equal(at.OpenedAt) || !bt.SettledAt.Equal(at.SettledAt) || !bt.SnoozedUntil.Equal(at.SnoozedUntil)
}

func stopJudgedBy(checkpoint attention.Checkpoint, view sessionmonitor.View) time.Time {
	if checkpoint.Elapsed() {
		return time.Time{}
	}
	return view.LastModelRequestAt.V
}

func attentionKey(facts attention.Facts, view sessionmonitor.View) string {
	key := facts.Fingerprint() + "|" + view.LastModelRequestAt.V.UTC().Format(time.RFC3339Nano) + "|" + view.Turn.V.SettledAt.UTC().Format(time.RFC3339Nano)
	if facts.Checkpoint.Elapsed() {
		key += "|" + string(facts.Checkpoint) + "|" + elapsedSince(view).UTC().Format(time.RFC3339Nano)
	}
	return key
}

func attentionSubjects(facts attention.Facts) []string {
	var subjects []string
	if facts.Stake != nil {
		subjects = append(subjects, facts.Stake.ID)
	}
	for _, seed := range facts.Tended {
		subjects = append(subjects, seed.ID)
	}
	for _, wake := range facts.Wakes {
		if wake.Seed != "" {
			subjects = append(subjects, wake.Seed)
		}
	}
	for _, delegate := range facts.Delegates {
		subjects = append(subjects, string(delegate.Session))
		if delegate.Stake != "" {
			subjects = append(subjects, delegate.Stake)
		}
	}
	return subjects
}

func attentionVerdictEntry(session protocol.SessionID, at time.Time, facts attention.Facts, key string, stop time.Time, verdict attention.Verdict) attention.LogEntry {
	encoded, _ := json.Marshal(facts)
	return attention.LogEntry{Kind: attention.LogVerdict, At: at, Session: session, Checkpoint: facts.Checkpoint, Key: key, Stop: stop, Subjects: attentionSubjects(facts),
		Verdict: verdict.Kind, Decider: verdict.Decider, Label: verdict.Label, Reason: verdict.Reason, Failure: verdict.Failure,
		Fallback: verdict.Fallback, FallbackReason: verdict.FallbackReason, Probabilities: verdict.Probabilities, LatencyMs: verdict.Latency.Milliseconds(), Facts: encoded}
}

func (d *Daemon) recordAttentionVerdict(entry attention.LogEntry, verdict attention.Verdict) {
	a := &d.home.attention
	a.mu.Lock()
	if a.judged == nil {
		a.judged = map[protocol.SessionID]judgedFacts{}
	}
	a.judged[entry.Session] = judgedFrom(entry)
	a.mu.Unlock()
	d.appendAttentionLog(entry)
	d.logf("attention: session=%s checkpoint=%s %s", entry.Session, entry.Checkpoint, verdict)
	d.startAttentionFollowUp(entry.Session, entry.At, entry.Checkpoint, verdict)
}

func (d *Daemon) recordAttentionEscalation(entry attention.LogEntry) attention.LogEntry {
	a := &d.home.attention
	a.mu.Lock()
	previous := a.judged[entry.Session]
	entry.Kind = attention.LogVerdict
	entry.Key = previous.key
	entry.Stop = previous.stop
	entry.Subjects = previous.subjects
	if a.judged == nil {
		a.judged = map[protocol.SessionID]judgedFacts{}
	}
	a.judged[entry.Session] = judgedFrom(entry)
	a.mu.Unlock()
	d.appendAttentionLog(entry)
	verdict := attention.Verdict{Kind: entry.Verdict, Decider: entry.Decider, Label: entry.Label, Reason: entry.Reason}
	d.logf("attention: session=%s checkpoint=%s %s", entry.Session, entry.Checkpoint, verdict)
	d.startAttentionFollowUp(entry.Session, entry.At, entry.Checkpoint, verdict)
	return entry
}

func (d *Daemon) startAttentionFollowUp(session protocol.SessionID, at time.Time, checkpoint attention.Checkpoint, verdict attention.Verdict) {
	followUp := &attentionFollowUp{verdictAt: at, checkpoint: checkpoint, verdict: verdict}
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.followUps == nil {
		a.followUps = map[protocol.SessionID][]*attentionFollowUp{}
	}
	a.followUps[session] = append(a.followUps[session], followUp)
	followUp.timer = d.clock.AfterFunc(AttentionFollowUpTimer, attentionFollowUpWindow, func() {
		d.life.Do("attentionFollowUp", func() { d.resolveAttentionFollowUp(session, followUp, followUpNothing) })
	})
}

func (d *Daemon) resolveAttentionFollowUps(session protocol.SessionID, outcome string) {
	a := &d.home.attention
	a.mu.Lock()
	pending := slices.Clone(a.followUps[session])
	a.mu.Unlock()
	for _, followUp := range pending {
		d.resolveAttentionFollowUp(session, followUp, outcome)
	}
}

func (d *Daemon) resolveAttentionFollowUp(session protocol.SessionID, followUp *attentionFollowUp, outcome string) {
	a := &d.home.attention
	a.mu.Lock()
	pending := a.followUps[session]
	index := slices.Index(pending, followUp)
	if index >= 0 {
		a.followUps[session] = slices.Delete(pending, index, index+1)
	}
	a.mu.Unlock()
	if index < 0 {
		return
	}
	followUp.timer.Stop()
	d.recordAttentionFollowUp(session, followUp.verdictAt, followUp.checkpoint, followUp.verdict, outcome)
}

func (d *Daemon) recordAttentionFollowUp(session protocol.SessionID, verdictAt time.Time, checkpoint attention.Checkpoint, verdict attention.Verdict, outcome string) {
	d.appendAttentionLog(attention.LogEntry{Kind: attention.LogFollowUp, At: d.clock.Wall(), Session: session, VerdictAt: &verdictAt, FollowUp: outcome})
	if !d.analyticsCapturedSince(verdictAt) {
		return
	}
	props := attentionVerdictProps{Checkpoint: checkpoint, Verdict: verdict.Kind, Decider: verdict.Decider, Label: verdict.Label, Failure: verdict.Failure,
		Fallback: verdict.Fallback, LatencyMs: verdict.Latency.Milliseconds(), FollowUp: outcome}
	if cost := verdict.Cost; cost.Source != "" {
		props.TokensIn, props.TokensOut, props.USD, props.USDSource = protocol.Ptr(cost.TokensIn), protocol.Ptr(cost.TokensOut), cost.USD, cost.Source
	}
	if err := d.appendAnalyticsAt(analytics.StreamRun, "attention_verdict", string(session), verdictAt, props); err != nil {
		d.logf("analytics: %v", err)
	}
}
