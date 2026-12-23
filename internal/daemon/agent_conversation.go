package daemon

import (
	"context"
	"errors"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

type agentConversationObservation struct {
	SessionID      protocol.SessionID `json:"-"`
	NativeID       string             `json:"-"`
	TranscriptPath string             `json:"transcript_path,omitempty"`
	Run            string             `json:"-"`
	Forked         bool               `json:"-"`
}

func (d *Daemon) handleObserveAgentConversation(call socketCall, msg *protocol.SetSessionResumeIDMessage) {
	ctx, conn := call.ctx, call.conn
	terminal := protocol.TrimID(msg.ID)
	observation := agentConversationObservation{
		NativeID:       strings.TrimSpace(msg.ResumeSessionID),
		TranscriptPath: strings.TrimSpace(protocol.Deref(msg.TranscriptPath)),
		Run:            strings.TrimSpace(protocol.Deref(msg.LifecycleID)),
		Forked:         d.startsFork(terminal, strings.TrimSpace(protocol.Deref(msg.Source))),
	}
	if terminal == "" {
		d.sendError(conn, "missing id")
		return
	}
	if observation.NativeID == "" {
		d.sendError(conn, "missing resume_session_id")
		return
	}
	if wait := d.events().Moved(harness.FromTerminal(terminal), harness.Move{Conversation: observation.NativeID, Path: observation.TranscriptPath, Run: observation.Run, Forked: observation.Forked}); wait != nil {
		ctx, cancel := d.connectionContext(ctx, conn)
		defer cancel()
		if err := wait(ctx); err != nil {
			d.sendError(conn, err.Error())
			return
		}
	}
	d.sendOK(conn)
}

func (d *Daemon) startsFork(t protocol.TerminalID, source string) bool {
	sid := d.sessionInTerminal(t)
	profileID, err := d.store.SessionProfileID(sid)
	if err != nil {
		return false
	}
	session := d.profileStore(profileID).GetSession(sid)
	return session != nil && source != "" && source == d.signalsOf(session.Agent, session.Kind).ForkStart
}

func refused(err error) func(context.Context) error {
	return func(context.Context) error { return err }
}

func (d *Daemon) conversationMoved(terminal protocol.TerminalID, m harness.Move) func(context.Context) error {
	observation := agentConversationObservation{NativeID: m.Conversation, TranscriptPath: m.Path, Run: m.Run, Forked: m.Forked}
	if m.ServerConfirmed {
		d.conversationIn(terminal, observation)
		return nil
	}
	receipt, err := d.proposeMove(terminal, observation)
	if err != nil {
		return refused(err)
	}
	if !receipt.MustWait() {
		return nil
	}
	return receipt.Wait
}

func (d *Daemon) proposeMove(terminal protocol.TerminalID, observation agentConversationObservation) (*sessionmonitor.ConversationReceipt, error) {
	if _, view, _, ours := d.resolveCaller(terminal); ours {
		if view == "" {
			d.logf("agent conversation: no terminal shows the conversation of %s", terminal)
			return nil, nil
		}
		terminal = view
	}
	if observation.TranscriptPath == "" && !d.serverOwns(d.sessionInTerminal(terminal)) {
		d.logf("agent conversation: ignored pathless observation terminal=%s native=%s", terminal, observation.NativeID)
		return nil, nil
	}
	if session := d.store.Get(d.sessionInTerminal(terminal)); session != nil {
		if err := d.admitConversation(session, observation.NativeID); err != nil {
			return nil, err
		}
	}
	if held := d.store.GetSessionConversation(d.sessionInTerminal(terminal)).NativeID; held != "" && held != observation.NativeID {
		pausepoint.At(pausepoint.ConversationObserved)
	}
	receipt, accepted := d.conversationIn(terminal, observation)
	if !accepted {
		return nil, errors.New("conversation observation could not be saved")
	}
	return receipt, nil
}

func (d *Daemon) conversationIn(t harness.TerminalID, observation agentConversationObservation) (*sessionmonitor.ConversationReceipt, bool) {
	observation.SessionID = d.sessionInTerminal(t)
	return d.proposeMonitorConversation(observation, sessionmonitor.ConversationObserved, t)
}

func (d *Daemon) acceptMonitorConversation(source *sessionmonitor.Monitor, proposed sessionmonitor.Conversation, observation agentConversationObservation) bool {
	t := proposed.Terminal
	cur, placed := d.terminals().Showing(t)
	if current := d.store.Get(cur); !placed || (current != nil && d.lifetime(current.ID) != harness.InServer && !d.factsOrNone(current.Agent, current.Kind).ConversationIsSession) {
		observation.SessionID = d.sessionInTerminal(t)
		defer d.lockSessionLifecycles(observation.SessionID)()
		if source != nil {
			if pending, _ := source.PendingConversation(); pending != proposed {
				return false
			}
		}
		return d.observeOrQueueAgentConversation(observation)
	}
	held := d.store.GetSessionConversation(cur).NativeID
	var owner protocol.SessionID
	if held != observation.NativeID {
		owner = d.store.ConversationOwner(cur, observation.NativeID)
	}
	if held != "" && held != observation.NativeID {
		pausepoint.At(pausepoint.ConversationOwnerResolved)
	}
	defer d.lockSessionLifecycles(cur, owner)()
	ends := d.lockTerminalEnds(cur)
	defer ends.unlock()
	if source != nil {
		if pending, _ := source.PendingConversation(); pending != proposed {
			return false
		}
	}
	session := d.store.Get(cur)
	if shown, _ := d.terminals().Showing(t); shown != cur || session == nil || !d.terminalLive(t) {
		d.logf("agent conversation: dropped %s from terminal %s, which no longer runs session %s", observation.NativeID, t, cur)
		return false
	}
	if err := d.admitConversation(session, observation.NativeID); err != nil {
		d.logf("agent conversation refused: terminal=%s: %v", t, err)
		return false
	}
	if d.monitors().runReplaced(session.ID, proposed.Run) {
		d.logf("agent conversation: dropped %s from terminal %s, reported by run %s that a reload replaced", observation.NativeID, t, proposed.Run)
		return false
	}
	observation.SessionID = session.ID
	if held = d.store.GetSessionConversation(session.ID).NativeID; held == observation.NativeID {
		return d.applyAgentConversation(observation, d.store.TransitionSessionConversation)
	}
	if now := d.store.ConversationOwner(session.ID, observation.NativeID); now != owner {
		d.logf("agent conversation: dropped %s from terminal %s; its owner changed from %q to %q meanwhile", observation.NativeID, t, owner, now)
		return false
	}
	var err error
	switch {
	case owner == "" && held == "":
		return d.applyAgentConversation(observation, d.store.TransitionSessionConversation)
	case owner == "":
		err = d.opened(ends, t, session, observation)
	case d.ownerLive(owner) && !d.conversationShowsInManyTerminals(session.ID):
		return d.applyAgentConversation(observation, d.store.TransitionSessionConversation)
	default:
		err = d.shows(ends, t, session, owner, observation)
	}
	if err != nil {
		d.logf("agent conversation: terminal %s could not move on from session %s for %s; it keeps it: %v", t, session.ID, observation.NativeID, err)
	}

	return err == nil
}

func (d *Daemon) ownerLive(owner protocol.SessionID) bool {
	return d.sessionHasLiveWorker(owner)
}

func (d *Daemon) observeOrQueueAgentConversation(observation agentConversationObservation) bool {
	m := d.sessionMonitor(observation.SessionID)
	if m == nil {
		return false
	}
	if m.QueueConversationWhile(func() bool { return d.store.Get(observation.SessionID) == nil }, observation.monitored()) {
		return true
	}
	return d.applyAgentConversation(observation, d.store.TransitionSessionConversation)
}

func (d *Daemon) consumeQueuedAgentConversation(sessionID protocol.SessionID) (agentConversationObservation, bool) {
	sessionID = protocol.TrimID(sessionID)
	observation, ok := d.sessionMonitor(sessionID).TakeQueuedConversation()
	if !ok {
		return agentConversationObservation{}, false
	}
	return agentConversationObservation{SessionID: sessionID, NativeID: observation.NativeID, TranscriptPath: observation.TranscriptPath, Forked: observation.Forked}, true
}

func (o agentConversationObservation) monitored() sessionmonitor.ConversationObservation {
	return sessionmonitor.ConversationObservation{NativeID: o.NativeID, TranscriptPath: o.TranscriptPath, Forked: o.Forked}
}

func (d *Daemon) proposeMonitorConversation(observation agentConversationObservation, proposal sessionmonitor.ConversationProposal, terminal harness.TerminalID) (*sessionmonitor.ConversationReceipt, bool) {
	run := observation.Run
	if run == "" && terminal != "" {
		run, _ = d.runtimeLifecycle(terminal)
	}
	return d.monitorInTerminal(terminal, observation.SessionID).ProposeConversation(observation.monitored(), proposal, terminal, run)
}

func (d *Daemon) observeAgentConversation(observation agentConversationObservation) {
	d.proposeMonitorConversation(observation, sessionmonitor.ConversationObserved, "")
}

func (d *Daemon) applyAgentConversation(observation agentConversationObservation, transition func(sessionID protocol.SessionID, nativeID string, transcriptPath string) (bool, error)) bool {
	changed, err := transition(observation.SessionID, observation.NativeID, observation.TranscriptPath)
	if errors.Is(err, store.ErrConversationClaimed) {
		d.logf("agent conversation: %s is bound to another session, session=%s", observation.NativeID, observation.SessionID)
		return false
	}
	if err != nil {
		d.logf("agent conversation: transition failed session=%s native=%s: %v", observation.SessionID, observation.NativeID, err)
		return false
	}
	if !changed {
		return true
	}

	d.resetSessionActivityRuntime(observation.SessionID)
	d.publishFact(FactSessionConversationChanged, string(observation.SessionID), observation)
	d.mirrorLabel(observation.SessionID)
	return true
}

func (d *Daemon) resetSessionActivityRuntime(sessionID protocol.SessionID) {
	d.home.sessionActivityRunsMu.Lock()
	delete(d.home.sessionActivityRuns, sessionID)
	d.home.sessionActivityRunsMu.Unlock()
}

func (d *Daemon) replayPendingConversations() {
	for id, raw := range d.store.PendingSessionConversations() {
		if d.sessionMonitor(id) != nil {
			continue
		}
		pending := decodePendingConversations(raw)
		if len(pending) == 0 {
			continue
		}
		shown, ok := d.shownIn(pending[0].Terminal)
		if !ok {
			continue
		}
		launch := d.monitorLaunch(shown)
		launch.PendingConversations = pending
		conversation := d.store.GetSessionConversation(id)
		if saved := d.store.SessionRuntimeRecords(id); saved.HomeID != "" {
			conversation.NativeID, conversation.TranscriptPath = saved.ConversationNativeID, saved.ConversationTranscriptPath
		}
		launch.Conversation = sessionmonitor.ConversationObservation{NativeID: conversation.NativeID, TranscriptPath: conversation.TranscriptPath}
		if cost, err := d.store.SessionCostCheckpoint(id); err == nil {
			launch.Cost = cost
		}
		r := d.monitors()
		links := d.recordedLinks(id)
		copied := d.copiedSession(id)
		r.registry.Start(nil, sessionmonitor.Start{
			Session: id, Terminal: pending[0].Terminal, Conversation: conversation.NativeID,
			Linked: launch.Lifetime == harness.InServer,
			Launch: func() sessionmonitor.Launch { return launch },
			Policy: d.monitorPolicyFrom(d.monitorPolicySources(), shown),
			OnStart: func(m *sessionmonitor.Monitor, initial sessionmonitor.View) {
				initial.PullRequests.Entries = links
				r.mu.Lock()
				r.bindLocked(id, m, initial, copied)
				r.mu.Unlock()
			},
		})
	}

	for _, monitor := range d.monitors().each() {
		monitor.RebuildCandidates()
		if _, ok := monitor.PendingConversation(); ok {
			monitor.Refresh()
		}
	}
}
