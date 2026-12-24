package daemon

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/who"
)

const (
	AttentionNoticeTimer stepclock.Name = "attention_notice"

	// D12 and Q6 on s-4kr3bn set both: an agent or a dispatcher has 5 min to answer a supervisor notice, and
	// an agent a restart wakes gets no notice in the same 5 min.
	attentionNoticeAnswerWindow = 5 * time.Minute
	attentionNoticeHoldAtStart  = 5 * time.Minute

	attentionNoticeSource = "attention-supervisor"
	waitNoticeKey         = "background-wait"
)

type surfacedTurn struct {
	openedAt  time.Time
	attention protocol.SessionAttention
}

type supervisedWait struct {
	since       time.Time
	notice      attention.Checkpoint
	noticedAt   time.Time
	silent      time.Time
	answered    bool
	keptWaiting bool
	deadline    stepclock.Timer
}

func (w *supervisedWait) stopDeadline() {
	if w.deadline != nil {
		w.deadline.Stop()
		w.deadline = nil
	}
}

type dispatcherNotice struct {
	notice attention.LogEntry
	timer  stepclock.Timer
}

func (n *dispatcherNotice) stopTimer() {
	if n.timer != nil {
		n.timer.Stop()
		n.timer = nil
	}
}

func sessionAttention(entry attention.LogEntry, at time.Time) protocol.SessionAttention {
	verdict := protocol.SessionAttention{Verdict: string(entry.Verdict), Decider: entry.Decider, Reason: entry.Reason, At: at.UTC().Format(time.RFC3339Nano)}
	if entry.Label != "" {
		verdict.Label = protocol.Ptr(string(entry.Label))
	}
	if entry.Fallback != "" {
		verdict.Fallback = protocol.Ptr(string(entry.Fallback))
		verdict.FallbackReason = protocol.Ptr(entry.FallbackReason)
	}
	return verdict
}

func (d *Daemon) actOnAttentionVerdict(verdict attention.LogEntry, facts attention.Facts, raw attention.Verdict) (bool, protocol.SessionID) {
	record := func() {
		if verdict.Verdict != attention.Finished && verdict.Decider != attention.DeciderNone {
			d.endFinished(verdict.Session)
		}
		d.recordAttentionVerdict(verdict, raw)
	}
	if facts.TurnOwed || facts.OpenTool != nil || verdict.Verdict == attention.Finished && !restingAt(facts.State) {
		record()
		return true, ""
	}
	if attention.ClosesAgent(verdict.Decider) && facts.Stake != nil {
		return d.closeFinishedDelegate(verdict, facts.Stake, raw), ""
	}
	if view, _ := d.sessionRuntimeView(verdict.Session); verdict.Checkpoint.Elapsed() && waitsOnBackground(view) && !onlyTheUserCanAct(verdict) {
		record()
		if verdict.Checkpoint != attention.CheckpointElapsed20m || verdict.Verdict == attention.Open {
			d.checkOnWait(verdict, facts, view)
		}
		return true, ""
	}
	return d.raiseAttentionWithTarget(verdict, record)
}

func onlyTheUserCanAct(verdict attention.LogEntry) bool {
	return verdict.Verdict == attention.Open && (verdict.Label == attention.LabelAsksYou || verdict.Label == attention.LabelUnreadReport)
}

func asksUser(verdict attention.LogEntry) bool {
	return verdict.Verdict == attention.Open && verdict.Label == attention.LabelAsksYou
}

func (d *Daemon) raiseAttention(verdict attention.LogEntry, beforeLog func()) bool {
	acted, _ := d.raiseAttentionWithTarget(verdict, beforeLog)
	return acted
}

func (d *Daemon) raiseAttentionWithTarget(verdict attention.LogEntry, beforeLog func()) (bool, protocol.SessionID) {
	if verdict.Verdict != attention.Open && verdict.Verdict != attention.Finished {
		if beforeLog != nil {
			beforeLog()
		}
		return true, ""
	}
	if !asksUser(verdict) {
		if dispatcher, ok := d.dispatcherToAsk(verdict.Session); ok {
			if beforeLog != nil {
				beforeLog()
			}
			d.askDispatcher(dispatcher, verdict)
			return true, dispatcher
		}
	}
	if verdict.Verdict == attention.Finished {
		if beforeLog != nil {
			beforeLog()
		}
		d.checkFinished(verdict)
		return true, ""
	}
	return d.surfaceAttention(verdict, beforeLog), ""
}

func (d *Daemon) dispatcherToAsk(session protocol.SessionID) (protocol.SessionID, bool) {
	dispatch, delegated := d.gardenDispatch(session)
	if !delegated {
		return "", false
	}
	stake, _ := d.gardenDispatchCrown(session)
	if d.resultRecipient(session, stake, dispatch) != attention.ResultToDispatcher {
		return "", false
	}
	return d.dispatcherAwake(dispatch.Dispatcher)
}

func (d *Daemon) surfaceAttention(verdict attention.LogEntry, beforeLog func()) bool {
	if !d.on(setting.AttentionSupervisor) {
		if beforeLog != nil {
			beforeLog()
		}
		return true
	}
	result, err := d.monitorCommand(verdict.Session, "surface", time.Time{}, "")
	if err != nil {
		if outpostAttentionUnavailable(d.sessionHost(verdict.Session), err) {
			d.logf("attention: session=%s surface deferred: %v", verdict.Session, err)
			return false
		}
		if beforeLog != nil {
			beforeLog()
		}
		d.logf("attention: session=%s surface refused: %v", verdict.Session, err)
		return true
	}
	if beforeLog != nil {
		beforeLog()
	}
	opened, err := parseMonitorTime(result.OpenedAt)
	if err != nil {
		d.logf("attention: session=%s surface: %v", verdict.Session, err)
		return true
	}
	surfaced := attention.LogEntry{Kind: attention.LogSurfaced, At: opened, Session: verdict.Session, VerdictAt: &verdict.At,
		Verdict: verdict.Verdict, Decider: verdict.Decider, Label: verdict.Label, Reason: verdict.Reason}
	d.appendAttentionLog(surfaced)
	d.home.attention.surface(surfaced)
	d.broadcastSessionStateChanged(verdict.Session)
	return true
}

func (d *Daemon) sendSupervisorNotice(kind protocol.SupervisorNoticeKind, verdict attention.LogEntry, to who.Address, key, text string) bool {
	about := verdict.Session
	if !d.on(setting.AttentionSupervisor) {
		d.logf("attention: session=%s would send %s this notice: %q", about, to, text)
		return false
	}
	notice := &protocol.SupervisorNotice{Kind: kind, Checkpoint: string(verdict.Checkpoint), VerdictAt: verdict.At.UTC().Format(time.RFC3339Nano), About: about}
	if _, err := d.sendToInbox(inbox.Item{To: to, Kind: inbox.Notice, Source: attentionNoticeSource, Key: key, Text: text, Notice: notice}); err != nil {
		d.logf("attention: session=%s notice to %s: %v", about, to, err)
		return false
	}
	return true
}

func (d *Daemon) checkOnWait(verdict attention.LogEntry, facts attention.Facts, view sessionmonitor.View) {
	session := verdict.Session
	noticedAt := d.clock.Wall()
	wait := &supervisedWait{since: elapsedSince(view), notice: verdict.Checkpoint, noticedAt: noticedAt, silent: view.LastModelRequestAt.V}
	answered := false
	a := &d.home.attention
	a.mu.Lock()
	previous := a.waits[session]
	if previous != nil {
		wait.since, answered = previous.since, previous.answered
	}
	if a.waits == nil {
		a.waits = map[protocol.SessionID]*supervisedWait{}
	}
	a.waits[session] = wait
	d.armWaitDeadlineLocked(session, wait, noticedAt.Add(attentionNoticeAnswerWindow))
	a.mu.Unlock()
	answer := ""
	if answered {
		answer = strings.TrimSpace(statemarker.Strip(facts.LastMessage))
	}
	sent := d.sendSupervisorNotice(protocol.SupervisorNoticeKindWaitCheck, verdict, who.ToSession(session), waitNoticeKey, waitCheckText(verdict.Checkpoint, facts, noticedAt.Sub(wait.since), answer))
	a.mu.Lock()
	if !sent {
		if a.endWaitLocked(session, wait) && previous != nil {
			a.waits[session] = previous
		}
		a.mu.Unlock()
		return
	}
	if previous != nil {
		previous.stopDeadline()
	}
	a.mu.Unlock()
	d.appendAttentionLog(attention.LogEntry{Kind: attention.LogNotice, At: noticedAt, Session: session, To: session, Checkpoint: verdict.Checkpoint, WaitSince: wait.since, SilentSince: wait.silent})
}

func (a *attentionCheckpoints) waitCurrent(session protocol.SessionID, wait *supervisedWait) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.waits[session] == wait
}

func (d *Daemon) armWaitDeadlineLocked(session protocol.SessionID, wait *supervisedWait, at time.Time) {
	wait.stopDeadline()
	silent, notice := wait.silent, wait.notice
	wait.deadline = d.clock.AfterFuncAt(AttentionNoticeTimer, at, func() {
		d.life.Do("attentionWaitNotice", func() {
			if !d.home.Active() || !d.home.attention.waitCurrent(session, wait) {
				return
			}
			view, _ := d.sessionRuntimeView(session)
			if !view.LastModelRequestAt.V.Equal(silent) {
				return
			}
			if d.store.Get(session) == nil || !d.on(setting.AttentionSupervisor) {
				d.endWait(session, wait)
				return
			}
			escalation := attention.LogEntry{At: d.clock.Wall(), Session: session, Checkpoint: notice, Verdict: attention.Open, Decider: "rule:notice_unanswered", Label: attention.LabelStuckWait,
				Reason: fmt.Sprintf("no model request within %s of the supervisor's %s check of its background wait", minutesText(attentionNoticeAnswerWindow), checkpointAge(notice))}
			if !d.raiseAttention(escalation, func() { d.recordAttentionEscalation(escalation) }) {
				a := &d.home.attention
				a.mu.Lock()
				if a.waits[session] == wait {
					wait.deadline = nil
				}
				a.mu.Unlock()
				return
			}
			d.endWait(session, wait)
		})
	})
}

func (d *Daemon) escalateKeptWaiting(session protocol.SessionID, wait *supervisedWait) {
	if !d.home.Active() || !d.home.attention.waitCurrent(session, wait) {
		return
	}
	if d.store.Get(session) == nil || !d.on(setting.AttentionSupervisor) {
		d.endWait(session, wait)
		return
	}
	escalation := attention.LogEntry{At: d.clock.Wall(), Session: session, Checkpoint: attention.CheckpointElapsed4h, Verdict: attention.Open, Decider: "rule:kept_waiting", Label: attention.LabelStuckWait,
		Reason: "kept waiting after the supervisor's last check of its background wait"}
	if !d.raiseAttention(escalation, func() { d.recordAttentionEscalation(escalation) }) {
		return
	}
	d.endWait(session, wait)
}

func (d *Daemon) resumeWait(session protocol.SessionID, view sessionmonitor.View) {
	a := &d.home.attention
	a.mu.Lock()
	wait := a.waits[session]
	if wait == nil {
		a.mu.Unlock()
		return
	}
	if wait.keptWaiting {
		a.mu.Unlock()
		d.escalateKeptWaiting(session, wait)
		return
	}
	if wait.answered || wait.deadline != nil {
		a.mu.Unlock()
		return
	}
	if !view.LastModelRequestAt.V.Equal(wait.silent) {
		wait.answered = true
		a.mu.Unlock()
		return
	}
	d.armWaitDeadlineLocked(session, wait, latest(wait.noticedAt.Add(attentionNoticeAnswerWindow), a.startedAt.Add(attentionNoticeHoldAtStart)))
	a.mu.Unlock()
}

func waitResting(view sessionmonitor.View) bool {
	return !sessionmonitor.RunsIn(view.State.V.State) || view.State.V.Reason == string(sessionstate.ReasonBackgroundParked)
}

func (d *Daemon) observeWait(session protocol.SessionID, previous, view sessionmonitor.View) func() {
	a := &d.home.attention
	a.mu.Lock()
	wait := a.waits[session]
	if wait == nil {
		a.mu.Unlock()
		return nil
	}
	moved := false
	if !view.LastModelRequestAt.V.Equal(previous.LastModelRequestAt.V) {
		if wait.answered {
			moved = true
		} else {
			wait.answered = true
			wait.stopDeadline()
		}
	}
	resting := waitResting(view)
	over := resting && !waitsOnBackground(view)
	stopped := resting && (!waitResting(previous) || view.State.V.Sequence != previous.State.V.Sequence)
	keptWaiting := !moved && !over && stopped && wait.answered && wait.notice == attention.CheckpointElapsed4h && !wait.keptWaiting
	if keptWaiting {
		wait.keptWaiting = true
	}
	a.mu.Unlock()
	if moved || over {
		d.endWait(session, wait)
		return nil
	}
	if keptWaiting {
		return func() { d.escalateKeptWaiting(session, wait) }
	}
	return nil
}

func (d *Daemon) endWait(session protocol.SessionID, wait *supervisedWait) bool {
	a := &d.home.attention
	a.mu.Lock()
	ended := a.endWaitLocked(session, wait)
	a.mu.Unlock()
	if ended {
		d.appendAttentionLog(attention.LogEntry{Kind: attention.LogWaitEnded, At: d.clock.Wall(), Session: session})
	}
	return ended
}

func (a *attentionCheckpoints) endWaitLocked(session protocol.SessionID, wait *supervisedWait) bool {
	if a.waits[session] != wait {
		return false
	}
	wait.stopDeadline()
	delete(a.waits, session)
	return true
}

func (d *Daemon) askDispatcher(dispatcher protocol.SessionID, verdict attention.LogEntry) {
	delegate := verdict.Session
	record := d.store.Get(delegate)
	if record == nil {
		return
	}
	text := prompts.RenderText("attention", "delegate-check", prompts.Values{
		"delegate": sessionDisplayName(record), "session": shortSessionID(delegate), "finished": strconv.FormatBool(verdict.Verdict == attention.Finished), "reason": verdict.Reason})
	to, reachable := d.workMailOf(dispatcher)
	if !reachable || !d.sendSupervisorNotice(protocol.SupervisorNoticeKindDelegateCheck, verdict, to, "delegate/"+string(delegate), text) {
		return
	}
	asking, _ := d.sessionRuntimeView(dispatcher)
	delegateView, _ := d.sessionRuntimeView(delegate)
	notice := attention.LogEntry{Kind: attention.LogNotice, At: d.clock.Wall(), Session: delegate, To: dispatcher, Checkpoint: verdict.Checkpoint,
		Stop: delegateView.LastModelRequestAt.V, SilentSince: asking.LastModelRequestAt.V, VerdictAt: &verdict.At, Verdict: verdict.Verdict, Decider: verdict.Decider, Label: verdict.Label, Reason: verdict.Reason}
	d.appendAttentionLog(notice)
	d.awaitDispatcher(notice)
}

func (d *Daemon) awaitDispatcher(notice attention.LogEntry) {
	if !d.home.Active() {
		return
	}
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	if !d.home.Active() {
		return
	}
	d.awaitDispatcherLocked(notice)
}

func (d *Daemon) resumeDispatcherNotice(session protocol.SessionID) {
	if !d.home.Active() {
		return
	}
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	if !d.home.Active() {
		return
	}
	pending := a.dispatcherAsks[session]
	if pending == nil || pending.timer != nil {
		return
	}
	d.awaitDispatcherLocked(pending.notice)
}

func (d *Daemon) awaitDispatcherLocked(notice attention.LogEntry) {
	delegate, dispatcher, silent := notice.Session, notice.To, notice.SilentSince
	surface := attention.LogEntry{Session: delegate, Checkpoint: notice.Checkpoint, Verdict: attention.Open, Decider: "rule:dispatcher_silent", Label: notice.Label,
		Reason: fmt.Sprintf("its dispatcher made no model request within %s of the supervisor's notice: %s", minutesText(attentionNoticeAnswerWindow), notice.Reason)}
	a := &d.home.attention
	if asked := a.dispatcherAsks[delegate]; asked != nil {
		asked.stopTimer()
	}
	if a.dispatcherAsks == nil {
		a.dispatcherAsks = map[protocol.SessionID]*dispatcherNotice{}
	}
	pending := &dispatcherNotice{notice: notice}
	deadline := latest(notice.At.Add(attentionNoticeAnswerWindow), a.startedAt.Add(attentionNoticeHoldAtStart))
	pending.timer = d.clock.AfterFuncAt(AttentionNoticeTimer, deadline, func() {
		d.life.Do("attentionDispatcherNotice", func() {
			if !d.home.Active() {
				return
			}
			a.mu.Lock()
			current := a.dispatcherAsks[delegate] == pending
			if current {
				delete(a.dispatcherAsks, delegate)
			}
			a.mu.Unlock()
			if !current {
				return
			}
			view, bound := d.sessionRuntimeView(dispatcher)
			answered := bound && !view.LastModelRequestAt.V.Equal(silent)
			delegateView, _ := d.sessionRuntimeView(delegate)
			delegateMoved := !notice.Stop.IsZero() && !delegateView.LastModelRequestAt.V.Equal(notice.Stop)
			switch {
			case answered || delegateMoved || d.store.Get(delegate) == nil:
			case notice.Verdict == attention.Finished:
				d.markFinished(noticedVerdict(notice))
			default:
				now := d.clock.Wall()
				turn := delegateView.Turn.V
				if !d.on(setting.AttentionSupervisor) || turn.OpenedAt.After(turn.SettledAt) || d.snoozing(turn.SnoozedUntil) ||
					(!notice.Checkpoint.Elapsed() && !restingAt(delegateView.State.V.State)) {
					break
				}
				surface.At = now
				if !d.surfaceAttention(surface, func() { d.recordAttentionEscalation(surface) }) {
					a.mu.Lock()
					if a.loaded && d.store.Get(delegate) != nil {
						if a.dispatcherAsks == nil {
							a.dispatcherAsks = map[protocol.SessionID]*dispatcherNotice{}
						}
						if a.dispatcherAsks[delegate] == nil {
							a.dispatcherAsks[delegate] = &dispatcherNotice{notice: notice}
						}
					}
					a.mu.Unlock()
					return
				}
			}
			d.appendAttentionLog(attention.LogEntry{Kind: attention.LogNoticeDeadline, At: d.clock.Wall(), Session: delegate, To: dispatcher})
		})
	})
	a.dispatcherAsks[delegate] = pending
}

func noticedVerdict(notice attention.LogEntry) attention.LogEntry {
	verdict := notice
	verdict.Kind, verdict.To, verdict.SilentSince = attention.LogVerdict, "", time.Time{}
	if notice.VerdictAt != nil {
		verdict.At = *notice.VerdictAt
	}
	return verdict
}

func waitCheckText(checkpoint attention.Checkpoint, facts attention.Facts, waited time.Duration, answer string) string {
	wait, age, silent := "wait", waited, waited
	if task, ok := oldestTask(facts.Background.Tasks); ok {
		wait, age = "task "+taskName(task), time.Duration(task.Age)
	}
	if facts.SinceModelRequest != nil {
		silent = time.Duration(*facts.SinceModelRequest)
	}
	return prompts.RenderText("attention", "wait-check", prompts.Values{
		"wait": wait, "age": minutesText(age), "silent": minutesText(silent),
		"last": strconv.FormatBool(checkpoint == attention.CheckpointElapsed4h), "answer": answer})
}

func oldestTask(tasks []attention.Task) (attention.Task, bool) {
	if len(tasks) == 0 {
		return attention.Task{}, false
	}
	return slices.MaxFunc(tasks, func(a, b attention.Task) int { return int(a.Age - b.Age) }), true
}

func taskName(task attention.Task) string {
	name := task.Description
	for _, alternative := range []string{task.Command, task.Name, task.AgentType, task.Tool, task.Kind} {
		if name == "" {
			name = alternative
		}
	}
	if task.ID == "" {
		return strconv.Quote(name)
	}
	return fmt.Sprintf("%q (%s)", name, task.ID)
}

func checkpointAge(checkpoint attention.Checkpoint) string {
	for _, step := range attentionElapsedSteps {
		if step.checkpoint == checkpoint {
			return minutesText(step.after)
		}
	}
	return string(checkpoint)
}

func minutesText(d time.Duration) string {
	minutes := int(d.Round(time.Minute) / time.Minute)
	switch {
	case minutes < 60:
		return fmt.Sprintf("%d min", minutes)
	case minutes%60 == 0:
		return fmt.Sprintf("%d h", minutes/60)
	default:
		return fmt.Sprintf("%d h %d min", minutes/60, minutes%60)
	}
}

func (a *attentionCheckpoints) surface(entry attention.LogEntry) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.surfaceLocked(entry)
}

func (a *attentionCheckpoints) surfaceLocked(entry attention.LogEntry) {
	if a.surfaced == nil {
		a.surfaced = map[protocol.SessionID]surfacedTurn{}
	}
	a.surfaced[entry.Session] = surfacedTurn{openedAt: entry.At, attention: sessionAttention(entry, *entry.VerdictAt)}
}

func (d *Daemon) decorateSessionAttention(clone *protocol.Session) {
	clone.Attention = nil
	if !protocol.Deref(clone.TurnOwed) || clone.TurnOpenedAt == nil {
		clone.Attention = d.finishedMark(clone.ID)
		return
	}
	d.home.attention.mu.Lock()
	surfaced, ok := d.home.attention.surfaced[clone.ID]
	d.home.attention.mu.Unlock()
	if opened, err := time.Parse(time.RFC3339Nano, *clone.TurnOpenedAt); ok && err == nil && opened.Equal(surfaced.openedAt) {
		clone.Attention = &surfaced.attention
	}
}

func (d *Daemon) latestAttentionVerdict(session protocol.SessionID) *protocol.SessionAttention {
	d.home.attention.mu.Lock()
	defer d.home.attention.mu.Unlock()
	judged, ok := d.home.attention.judged[session]
	if !ok {
		return nil
	}
	return &judged.verdict
}
