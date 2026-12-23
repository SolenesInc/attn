package daemon

import (
	"context"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

type harnessEvents struct{ daemon *Daemon }

func (d *Daemon) events() harness.Events { return harnessEvents{daemon: d} }

var fencedTurnStates = map[harness.Turn]string{
	harness.TurnUnknown:  protocol.StateUnknown,
	harness.TurnRunning:  protocol.StateWorking,
	harness.TurnApproval: protocol.StatePendingApproval,
	harness.TurnQuestion: protocol.StateWaitingInput,
	harness.TurnEnded:    protocol.StateIdle,
	harness.TurnFailed:   protocol.StateIdle,
}

var programStatusOfTurn = map[harness.Turn]string{
	harness.TurnRunning:  pty.ProgramWorking,
	harness.TurnApproval: pty.ProgramBlockedPermission,
	harness.TurnQuestion: pty.ProgramBlockedQuestion,
	harness.TurnEnded:    pty.ProgramIdle,
}

func (e harnessEvents) reported(session protocol.SessionID, inferred bool) {
	if inferred {
		return
	}
	if monitor := e.daemon.sessionMonitor(session); monitor != nil {
		monitor.Reported()
		return
	}
	e.daemon.noteLaunchStarted(session)
}

func (e harnessEvents) resolve(r harness.Reporter) (protocol.SessionID, *sessionmonitor.Monitor) {
	if terminal := r.Terminal(); terminal != "" {
		session := e.daemon.sessionInTerminal(terminal)
		return session, e.daemon.monitorInTerminal(terminal, session)
	}
	return r.Session(), e.daemon.sessionMonitor(r.Session())
}

func (e harnessEvents) Turn(r harness.Reporter, at time.Time, event harness.TurnEvent) {
	session, monitor := e.resolve(r)
	e.reported(session, event.Inferred)
	if event.Epoch != "" {
		e.fencedTurn(session, at, event)
		return
	}
	if said := event.Said; said != nil && !event.Status {
		monitor.RecordRunAnswer(*said)
	}
	switch {
	case event.Status:
		monitor.RecordServerStatus(programStatusOfTurn[event.Turn], at)
	case event.Turn == harness.TurnRunning:
		monitor.RecordBracket(protocol.StateWorking)
		monitor.ReportStep(at)
	case event.Turn == harness.TurnApproval:
		monitor.RecordApproval(event.Detail)
	case event.Turn == harness.TurnQuestion:
		monitor.RecordBracket(protocol.StateWaitingInput)
	case event.Turn == harness.TurnPromptIdle:
		monitor.RecordPromptIdle()
	case event.Turn == harness.TurnAborted:
		monitor.RecordTurnAborted(event.Detail, at, at)
	case event.Turn == harness.TurnFailed:
		monitor.RecordStopFailure(event.Detail, "")
	case event.Turn == harness.TurnEnded && event.Stop == nil:
		monitor.RecordBracket(protocol.StateIdle)
	case event.Turn == harness.TurnEnded:
		if left := event.Stop.Left; left != nil {
			monitor.RecordBackgroundReported()
			monitor.RecordStopFacts(len(left.Running) > 0, left.PendingCron)
		}
		if !event.Stop.Yielded {
			monitor.RecordTurnEnded(event.Stop.Classifies)
		}
	}
	if event.Completion != 0 {
		monitor.RecordServerCompletion(event.Completion)
	}
	if said := event.Said; said != nil && event.Status {
		e.daemon.goHeld("classifyServerAnswer", func(context.Context) { monitor.ClassifyMessage(*said, sessionmonitor.StopClassification{}) })
	}
}

func (e harnessEvents) Compaction(session protocol.SessionID, c harness.Compaction) {
	d := e.daemon
	switch c.Result {
	case harness.CompactionReady:
		d.kickCompactingClose(session)
	case harness.CompactionBusy:
		d.compactions.retryAfterBusy(d, session, c.Input, c.Reason)
	case harness.CompactionFailed:
		d.compactions.report(d, session, c.Input, compactOutcome{failed: c.Reason, turnUnknown: c.TurnUnknown})
	default:
		d.compactions.report(d, session, c.Input, compactOutcome{})
	}
}

func (e harnessEvents) Compacting(r harness.Reporter, active bool, trigger string) {
	session, monitor := e.resolve(r)
	e.reported(session, false)
	monitor.RecordCompaction(active, trigger)
}

func (e harnessEvents) fencedTurn(sessionID protocol.SessionID, at time.Time, event harness.TurnEvent) {
	apply := func() { e.applyFencedTurn(sessionID, at, event) }
	if !e.daemon.sessionMonitor(sessionID).QueueDuringLaunch("", event.Epoch, apply, func() {}) {
		apply()
	}
}

func (e harnessEvents) applyFencedTurn(sessionID protocol.SessionID, at time.Time, event harness.TurnEvent) {
	d := e.daemon
	if event.Stop != nil {
		e.applyRest(sessionID, event)
		return
	}
	state := fencedTurnStates[event.Turn]
	if event.Turn == harness.TurnFailed && d.monitors().monitor(sessionID).Policy().Bot {
		state = protocol.StateWaitingInput
	}
	if event.Restated {
		if session := d.store.Get(sessionID); session == nil || session.State != protocol.SessionStateUnknown {
			return
		}
		d.logf("link restates session=%s run=%s as %s after unknown", sessionID, event.Epoch, state)
	}
	var requestStartedAt time.Time
	if event.Turn == harness.TurnRunning {
		requestStartedAt = at
	}
	if !d.applyState(sessionID, sessionmonitor.Change{
		State:            state,
		RequestStartedAt: requestStartedAt,
		Cause:            sessionmonitor.LinkTurn{Run: event.Epoch, Seq: event.Seq, Silent: event.Silent},
		Origin:           sessionmonitor.Origin{Source: sessionmonitor.StateSourceLink, Detail: event.Epoch},
	}) {
		d.logf("link turn discarded: session=%s run=%s seq=%d state=%s", sessionID, event.Epoch, event.Seq, state)
	}
}

func (e harnessEvents) applyRest(sessionID protocol.SessionID, event harness.TurnEvent) {
	d := e.daemon
	monitor := d.sessionMonitor(sessionID)
	running := event.Stop.Left.Running
	if len(running) > 0 && monitor.Policy().ChiefOfStaff {
		event.Stop = nil
		e.applyFencedTurn(sessionID, d.clock.Wall(), event)
		return
	}
	if !monitor.RestLink(sessionmonitor.LinkTurn{Run: event.Epoch, Seq: event.Seq}, len(running) > 0, event.Stop.Classifies) {
		d.logf("link rest discarded: session=%s run=%s seq=%d", sessionID, event.Epoch, event.Seq)
		return
	}
	if event.Stop.Classifies {
		stop := sessionmonitor.StopClassification{Yielded: event.Stop.Yielded, RunningBackgroundTasks: runningWork(running)}
		d.goHeld("classifyChatRest", func(context.Context) { monitor.ClassifyMessage(protocol.Deref(event.Said), stop) })
	}
}

func (e harnessEvents) Prompt(r harness.Reporter, at time.Time, p harness.Prompt) {
	session, monitor := e.resolve(r)
	typed := false
	if p.Live {
		e.reported(session, false)
		typed = monitor.ObservePromptSubmitted(at)
		monitor.Touch(at)
	}
	if p.Titles {
		text, user := p.Text, typed || p.History
		e.daemon.life.Go("maybeGenerateSessionTitleFromPrompt", func() { monitor.TitleFromPrompt(text, user) })
	}
}

func (e harnessEvents) Tool(session protocol.SessionID, use harness.ToolUse) error {
	e.reported(session, false)
	d := e.daemon
	var failed []error
	if len(use.EditedFiles) > 0 && !d.recordEditedFiles(session, use.EditedFiles) {
		failed = append(failed, errors.New("edited file monitor view was not applied"))
	}
	for _, url := range use.PullRequests {
		rec, err := d.sessionPullRequestIdentity(session, session, url)
		if err == nil {
			err = d.recordSessionPullRequest(rec)
		}
		if err != nil {
			failed = append(failed, err)
		}
	}
	return errors.Join(failed...)
}

func (d *Daemon) recordEditedFiles(sessionID protocol.SessionID, paths []string) bool {
	if len(paths) == 0 {
		return true
	}
	now := d.clock.Wall()
	if monitor := d.sessionMonitor(sessionID); monitor != nil {
		return monitor.ReportEditedFiles(paths, now, d.awayFromHome(sessionID))
	}
	profileID := d.fileActivityProfileID(sessionID)
	for _, path := range paths {
		d.store.RecordFileActivity(store.FileActivity{ProfileID: profileID, Host: d.store.MachineID(), Path: path, Source: store.FileActivitySourceEdited, SessionID: sessionID, At: now})
		d.liveDocEdited(sessionID, path)
	}
	return true
}

func (e harnessEvents) Usage(session protocol.SessionID, source string, root bool, observations []sessioncost.Observation) {
	e.daemon.sessionMonitor(session).ReportServerUsage(source, root, observations)
}

func (e harnessEvents) Said(session protocol.SessionID, text string) {
	e.daemon.reportLinkedFiles(session, text)
}

func (e harnessEvents) Replied(session protocol.SessionID) {
	e.reported(session, false)
	e.daemon.publishFact(FactSessionAssistantWindowChanged, string(session), nil)
}

func (e harnessEvents) Named(session protocol.SessionID, title string) {
	e.daemon.sessionMonitor(session).ReportHarnessTitle(title)
}

func (e harnessEvents) Moved(r harness.Reporter, m harness.Move) func(context.Context) error {
	if terminal := r.Terminal(); terminal != "" {
		return e.daemon.conversationMoved(terminal, m)
	}
	receipt, err := e.daemon.persistResumeSessionID(r.Session(), m.Conversation)
	if err != nil {
		return refused(err)
	}
	if receipt == nil {
		return nil
	}
	return receipt.Wait
}

func (e harnessEvents) Adopted(a harness.Adoption) func(context.Context) error {
	return e.daemon.adoptServerConversation(a)
}

func (e harnessEvents) Returned(session protocol.SessionID, id, text string, turn harness.TurnUse) {
	e.daemon.returnInput(session, id, text, turn)
}

func (e harnessEvents) Settled(delivery string, ring protocol.InboxRingRecord, placed bool, takenAs *protocol.PeerTurn, done func()) {
	outcome := protocol.InboxRingOutcomeReturned
	if placed {
		outcome = protocol.InboxRingOutcomePlaced
	}
	e.daemon.enqueueHomeReport(protocol.InboxRingSettleMessage{Cmd: protocol.CmdInboxRingSettle, DeliveryID: delivery, Outcome: outcome, Ring: ring, TakenAs: takenAs}, done)
}

func (e harnessEvents) Left(session protocol.SessionID, to harness.Choice) {
	e.daemon.chatLeft(session, to)
}

func (e harnessEvents) Reloaded(session protocol.SessionID) {
	e.daemon.placeReturned(session)
}

func (e harnessEvents) Reach(session protocol.SessionID, r harness.Reach) {
	d := e.daemon
	if !r.Up && r.Reason != "" {
		d.enqueueHomeReport(protocol.ClaudeModReachReportMessage{Cmd: protocol.CmdClaudeModReachReport, SessionID: session, Change: protocol.ClaudeModReachChangeFirstPollMissed, Reason: protocol.Ptr(r.Reason)}, nil)
		return
	}
	d.enqueueHomeReport(protocol.ClaudeModReachReportMessage{Cmd: protocol.CmdClaudeModReachReport, SessionID: session, Change: protocol.ClaudeModReachChangeChanged}, nil)
	d.placeReturned(session)
	if !r.Up {
		d.kickCompactingClose(session)
	}
}
