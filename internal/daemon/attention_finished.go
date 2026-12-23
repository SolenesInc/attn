package daemon

import (
	"cmp"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	AttentionFinishedTimer stepclock.Name = "attention_finished"

	finishedNoticeKey   = "finished"
	settledWhenFinished = "it had finished and its turn was settled"
)

type finishedAgent struct {
	verdict   attention.LogEntry
	noticedAt time.Time
	silent    time.Time
	deadline  stepclock.Timer
	mark      *protocol.SessionAttention
}

func (f *finishedAgent) stopDeadline() {
	if f.deadline != nil {
		f.deadline.Stop()
	}
}

func (d *Daemon) checkFinished(verdict attention.LogEntry) {
	session := verdict.Session
	a := &d.home.attention
	a.mu.Lock()
	noticed := a.finished[session] != nil
	a.mu.Unlock()
	if noticed {
		d.markFinished(verdict)
		return
	}
	text := prompts.RenderText("attention", "finished-check", prompts.Values{"reason": verdict.Reason, "agent_tools": fmt.Sprint(d.sessionCarriesAgentTools(session))})
	if !d.sendSupervisorNotice(protocol.SupervisorNoticeKindFinishedCheck, verdict, who.ToSession(session), finishedNoticeKey, text) {
		return
	}
	view, _ := d.sessionRuntimeView(session)
	agent := &finishedAgent{verdict: verdict, noticedAt: d.clock.Wall(), silent: view.LastModelRequestAt.V}
	d.appendAttentionLog(attention.LogEntry{Kind: attention.LogNotice, At: agent.noticedAt, Session: session, To: session, Checkpoint: verdict.Checkpoint,
		VerdictAt: &verdict.At, Verdict: verdict.Verdict, Decider: verdict.Decider, Label: verdict.Label, Reason: verdict.Reason, SilentSince: agent.silent})
	a.mu.Lock()
	defer a.mu.Unlock()
	if previous := a.finished[session]; previous != nil {
		previous.stopDeadline()
	}
	if a.finished == nil {
		a.finished = map[protocol.SessionID]*finishedAgent{}
	}
	a.finished[session] = agent
	d.armFinishedDeadlineLocked(session, agent, agent.noticedAt.Add(attentionNoticeAnswerWindow))
}

func (d *Daemon) armFinishedDeadlineLocked(session protocol.SessionID, agent *finishedAgent, at time.Time) {
	agent.stopDeadline()
	agent.deadline = d.clock.AfterFuncAt(AttentionFinishedTimer, at, func() {
		d.life.Do("attentionFinishedNotice", func() {
			if !d.home.Active() {
				return
			}
			a := &d.home.attention
			a.mu.Lock()
			current := a.finished[session] == agent && agent.mark == nil
			a.mu.Unlock()
			if view, _ := d.sessionRuntimeView(session); current && view.LastModelRequestAt.V.Equal(agent.silent) {
				d.markFinished(agent.verdict)
			}
		})
	})
}

func (d *Daemon) markFinished(verdict attention.LogEntry) {
	if !d.home.Active() {
		return
	}
	session := verdict.Session
	if !d.on(setting.AttentionSupervisor) {
		d.logf("attention: session=%s would mark it finished: %s", session, verdict.Reason)
		return
	}
	if d.store.Get(session) == nil {
		return
	}
	view, _ := d.sessionRuntimeView(session)
	if !restingAt(view.State.V.State) {
		return
	}
	mark := sessionAttention(verdict, verdict.At)
	a := &d.home.attention
	a.mu.Lock()
	agent := a.finished[session]
	if agent == nil {
		agent = &finishedAgent{verdict: verdict}
		if a.finished == nil {
			a.finished = map[protocol.SessionID]*finishedAgent{}
		}
		a.finished[session] = agent
	}
	agent.stopDeadline()
	agent.silent, agent.mark = view.LastModelRequestAt.V, &mark
	a.mu.Unlock()
	d.appendAttentionLog(attention.LogEntry{Kind: attention.LogMarked, At: d.clock.Wall(), Session: session, VerdictAt: &verdict.At,
		Verdict: verdict.Verdict, Decider: verdict.Decider, Label: verdict.Label, Reason: verdict.Reason, SilentSince: agent.silent})
	d.broadcastSessionStateChanged(session)
}

func restingAt(state protocol.SessionState) bool {
	return state == protocol.SessionStateIdle || state == protocol.SessionStateWaitingInput
}

func (d *Daemon) observeFinished(session protocol.SessionID, previous, view sessionmonitor.View) {
	if view.LastModelRequestAt.V.Equal(previous.LastModelRequestAt.V) {
		return
	}
	d.unmarkAfterModelRequest(session, view)
}

func (d *Daemon) unmarkAfterModelRequest(session protocol.SessionID, view sessionmonitor.View) {
	a := &d.home.attention
	a.mu.Lock()
	agent := a.finished[session]
	moved := agent != nil && !view.LastModelRequestAt.V.Equal(agent.silent)
	marked := moved && agent.mark != nil
	if moved {
		agent.stopDeadline()
		agent.mark = nil
	}
	a.mu.Unlock()
	if marked {
		d.appendAttentionLog(attention.LogEntry{Kind: attention.LogUnmarked, At: d.clock.Wall(), Session: session})
		d.broadcastSessionStateChanged(session)
	}
}

func (d *Daemon) endFinished(session protocol.SessionID) {
	if agent := d.forgetFinished(session); agent != nil && agent.mark != nil {
		d.broadcastSessionStateChanged(session)
	}
}

func (d *Daemon) forgetFinished(session protocol.SessionID) *finishedAgent {
	a := &d.home.attention
	a.mu.Lock()
	agent := a.finished[session]
	if agent != nil {
		agent.stopDeadline()
		delete(a.finished, session)
	}
	a.mu.Unlock()
	if agent != nil {
		d.appendAttentionLog(attention.LogEntry{Kind: attention.LogFinishedEnded, At: d.clock.Wall(), Session: session})
	}
	return agent
}

func (d *Daemon) resumeFinished(session protocol.SessionID, view sessionmonitor.View) {
	d.unmarkAfterModelRequest(session, view)
	a := &d.home.attention
	a.mu.Lock()
	defer a.mu.Unlock()
	agent := a.finished[session]
	if agent == nil || agent.mark != nil || agent.deadline != nil || !view.LastModelRequestAt.V.Equal(agent.silent) {
		return
	}
	d.armFinishedDeadlineLocked(session, agent, latest(agent.noticedAt.Add(attentionNoticeAnswerWindow), a.startedAt.Add(attentionNoticeHoldAtStart)))
}

func (d *Daemon) finishedMark(session protocol.SessionID) *protocol.SessionAttention {
	a := &d.home.attention
	a.mu.Lock()
	var mark *protocol.SessionAttention
	if agent := a.finished[session]; agent != nil && agent.mark != nil {
		copied := *agent.mark
		mark = &copied
	}
	a.mu.Unlock()
	if mark == nil || !d.on(setting.AttentionSupervisor) {
		return nil
	}
	return mark
}

func (d *Daemon) settleClosesFinished(session protocol.SessionID) (bool, error) {
	if d.finishedMark(session) == nil {
		return false, nil
	}
	if view, _ := d.sessionRuntimeView(session); view.Turn.V.OpenedAt.After(view.Turn.V.SettledAt) {
		return false, nil
	}
	return true, d.closeBySupervisor(session, settledWhenFinished)
}

func (d *Daemon) closeFinishedDelegate(verdict attention.LogEntry, stake *attention.Seed, raw attention.Verdict) bool {
	session := verdict.Session
	reason := fmt.Sprintf("its seed %s was %s", cmp.Or(stake.Slug, stake.ID), stake.Status)
	if !d.on(setting.AttentionSupervisor) {
		d.recordAttentionVerdict(verdict, raw)
		d.logf("attention: session=%s would close it: %s", session, reason)
		return true
	}
	if err := d.closeBySupervisor(session, reason); err != nil {
		if _, unreachable := errors.AsType[*outpostUnreachableError](err); unreachable {
			d.logf("attention: session=%s close deferred: %v", session, err)
			return false
		}
		d.recordAttentionVerdict(verdict, raw)
		d.logf("attention: session=%s close: %v", session, err)
		return true
	}
	d.appendAttentionLog(verdict)
	d.logf("attention: session=%s checkpoint=%s %s", session, verdict.Checkpoint, raw)
	d.recordAttentionFollowUp(session, verdict.At, verdict.Checkpoint, raw, followUpClosed)
	return true
}

func (d *Daemon) closeBySupervisor(session protocol.SessionID, reason string) error {
	closing, err := d.beginSessionCloseAsUser(session, store.SessionClose{By: who.Supervisor(), Reason: reason}, nil)
	if err != nil {
		return err
	}
	d.finishSessionClose(session, closing)
	d.notifySupervisorClose(session, reason)
	return nil
}
