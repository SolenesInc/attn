package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/crashpoint"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
)

func (d *Daemon) runsHere(session *protocol.Session) bool {
	return session.Host == nil && !d.copiedSession(session.ID)
}

func (d *Daemon) copiedSession(id protocol.SessionID) bool {
	_, copied, _ := d.store.SessionHost(id)
	return copied || d.store.SessionRuntimeRecords(id).HomeID != ""
}

func (d *Daemon) homeHandlers(slot *bridgeSessionSlot) bridge.Handlers {
	return bridge.Handlers{
		bridgeCall:        d.callBridgeHandler(&terminalOrder{}, slot),
		bridgeForward:     d.forwardBridgeHandler(slot),
		appRelayChannel:   d.appRelayHandler(slot),
		bridgeBrout:       d.broutBridgeHandler(slot),
		artifactChannel:   d.artifactBridgeHandler(slot),
		fileTicketChannel: d.fileTicketBridgeHandler(slot),
	}
}

func (d *Daemon) applyMonitorView(ctx context.Context, msg protocol.ApplyMonitorViewMessage) (protocol.ApplyMonitorViewResult, error) {
	origin, remote := OriginOf(ctx)
	if remote && d.sessionHost(msg.SessionID) != origin.Host {
		return protocol.ApplyMonitorViewResult{}, fmt.Errorf("session %s does not run on %s", msg.SessionID, origin.Name)
	}
	var view sessionmonitor.View
	if err := json.Unmarshal([]byte(msg.View), &view); err != nil {
		return protocol.ApplyMonitorViewResult{}, err
	}
	if view.Epoch.V != msg.Epoch {
		return protocol.ApplyMonitorViewResult{}, fmt.Errorf("monitor epoch differs from its view")
	}
	if !d.applyHomeView(msg.SessionID, view, origin.Host, origin.session) {
		return protocol.ApplyMonitorViewResult{}, fmt.Errorf("monitor view was not applied")
	}
	proposed := view.PendingConversation.V
	if proposed.Terminal != "" {
		shown, _ := d.shownIn(proposed.Terminal)
		if held := d.store.GetSessionConversation(shown).NativeID; held != "" && held != proposed.NativeID {
			pausepoint.At(pausepoint.ConversationDecision)
		}
	}
	outcome := d.resolveMonitorConversation(msg.SessionID, proposed, nil)
	if outcome.Kind == sessionmonitor.OutcomeOpened || outcome.Kind == sessionmonitor.OutcomeShows {
		crashpoint.At("monitor-conversation-applied")
		pausepoint.At(pausepoint.ConversationMoveSaved)
	}
	result := protocol.ApplyMonitorViewResult{}
	if outcome.Conversation != "" {
		result.Outcome = &protocol.ConversationOutcome{Conversation: outcome.Conversation, Kind: protocol.ConversationOutcomeKind(outcome.Kind)}
		if outcome.Reason != "" {
			result.Outcome.Reason = &outcome.Reason
		}
	}
	return result, nil
}

const OutpostViewsRetryTimer stepclock.Name = "outpost-views-retry"

func (d *Daemon) sendOutpostViews(ctx context.Context, conn *bridge.Conn) {
	pausepoint.At(pausepoint.OutpostViewsSending)
	acknowledged := map[protocol.SessionID]sessionmonitor.View{}
	var retry time.Duration
	again := d.clock.NewTimer(OutpostViewsRetryTimer, time.Hour)
	again.Stop()
	defer again.Stop()
	for {
		var failure error
		r := d.monitors()
		changed := r.viewChanges()
		live := d.liveTerminals(ctx)
		for id, monitor := range r.each() {
			if !r.copied(id) {
				continue
			}
			view, applied := d.committedSessionView(id)
			if !applied {
				continue
			}
			if _, running := live[view.Key.V.Terminal]; !running && view.Key.V.Terminal != harness.ChatAnchor(id) && view.Exit.V == nil {
				continue
			}
			previous := acknowledged[id]
			if previous.Epoch.V == view.Epoch.V && previous.Revision.V >= view.Revision.V {
				continue
			}
			raw, err := json.Marshal(view)
			var result protocol.ApplyMonitorViewResult
			if err == nil {
				result, err = Call[protocol.ApplyMonitorViewResult](ctx, d.router(), protocol.ApplyMonitorViewMessage{Cmd: "apply_monitor_view", SessionID: id, Epoch: view.Epoch.V, View: string(raw)})
			}
			if err == nil && result.Outcome != nil {
				d.applyOutpostConversation(monitor, *result.Outcome)
			}
			if err != nil {
				failure = err
				break
			}
			acknowledged[id] = view
			if exit := view.Exit.V; exit != nil && !exit.Held && (previous.Epoch.V != view.Epoch.V || !sessionmonitor.SameExit(exit, previous.Exit.V)) {
				monitor.RecordExitPublished(*exit)
			}
		}
		again.Stop()
		if failure != nil {
			if retry == 0 {
				retry = jobs.DefaultBackoffBase
			} else {
				retry = min(retry*2, jobs.DefaultBackoffCap)
			}
			d.logf("outpost views: %v; sending again in %s", failure, retry)
			again.Reset(retry)
		} else {
			retry = 0
		}
		select {
		case <-changed:
		case <-again.C():
		case <-conn.Done():
			return
		case <-ctx.Done():
			return
		}
	}
}

func (d *Daemon) applyOutpostConversation(monitor *sessionmonitor.Monitor, reply protocol.ConversationOutcome) {
	outcome := sessionmonitor.ConversationOutcome{Conversation: reply.Conversation, Kind: sessionmonitor.ConversationOutcomeKind(reply.Kind), Reason: protocol.Deref(reply.Reason)}
	(monitorHost{daemon: d}).ConversationApplied(monitor, outcome)
}

func (d *Daemon) storedMonitorView(id protocol.SessionID) sessionmonitor.View {
	view, _ := d.storedMonitorViewIfKnown(id)
	return view
}

func (d *Daemon) storedMonitorViewIfKnown(id protocol.SessionID) (sessionmonitor.View, bool) {
	if d.store == nil {
		return sessionmonitor.View{}, false
	}
	launch, records := d.monitorLaunchWithRecords(id)
	if !launch.Known {
		return sessionmonitor.View{}, false
	}
	return sessionmonitor.View{
		Live:               sessionmonitor.Value[bool]{V: records.Live},
		State:              sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: launch.State, Since: launch.StateSince, Updated: launch.StateUpdated}},
		Turn:               sessionmonitor.Value[sessionmonitor.TurnStamps]{V: launch.Turn},
		Branch:             sessionmonitor.Value[attngit.BranchInfo]{V: launch.Branch},
		LastSeen:           sessionmonitor.Value[time.Time]{V: launch.LastSeen},
		LastModelRequestAt: sessionmonitor.Value[time.Time]{V: launch.LastModelRequestAt},
		HarnessTitle:       sessionmonitor.Value[string]{V: launch.HarnessTitle},
		RunRecord:          sessionmonitor.Value[sessionmonitor.RunRecord]{V: launch.RunRecord},
		Conversation:       sessionmonitor.Value[sessionmonitor.Conversation]{V: sessionmonitor.Conversation{ConversationObservation: launch.Conversation}},
		PullRequests:       sessionmonitor.KeyedSet[string, sessionmonitor.PullRequest]{Entries: d.recordedLinks(id)},
		SentFiles:          sessionmonitor.KeyedSet[string, sessionmonitor.FileReport]{Entries: launch.SentFiles},
		EditedFiles:        sessionmonitor.KeyedSet[string, sessionmonitor.FileReport]{Entries: launch.EditedFiles},
		CostInitialized:    sessionmonitor.Value[bool]{V: launch.Cost.Initialized},
		Cost:               sessionmonitor.KeyedSet[string, sessioncost.SourceTotals]{Entries: launch.Cost.SourceTotals()},
		Exit:               sessionmonitor.Value[*sessionmonitor.Exit]{V: launch.Exit},
		ServerCompletion:   sessionmonitor.Value[int64]{V: launch.ServerCompletion},
		BackgroundReported: sessionmonitor.Value[bool]{V: launch.Background.Reported},
		BackgroundTasks:    sessionmonitor.Value[[]sessionmonitor.BackgroundTask]{V: launch.Background.Tasks},
		NotificationStop:   sessionmonitor.Value[bool]{V: launch.NotificationStop},
		JudgedThrough:      sessionmonitor.Value[time.Time]{V: launch.JudgedThrough},
	}, true
}

func (d *Daemon) applyHomeView(id protocol.SessionID, view sessionmonitor.View, host string, session *bridgeSession) bool {
	r := d.monitors()
	if d.store.Get(id) == nil {
		return true
	}
	r.mu.Lock()
	missing := r.sessions[id] == nil
	r.mu.Unlock()
	if missing {
		stored := d.storedMonitorView(id)
		r.mu.Lock()
		if r.sessions[id] == nil {
			r.sessions[id] = newMonitorBinding(nil, stored, false)
			r.setSnapshotIfAbsent(id, stored)
		}
		r.mu.Unlock()
	}
	h := &monitorHome{daemon: d, bridge: session, host: host}
	h.session.Store(id)
	applied, after := h.apply(view, true)
	if after != nil {
		after()
	}
	return applied
}

func (d *Daemon) recoverSessionState(id protocol.SessionID) {
	if d.sessionHost(id) == "" {
		d.applyState(id, sessionmonitor.Change{State: string(protocol.SessionStateRecoverable), Cause: sessionmonitor.StartupRecovery{}})
		d.markSessionRecoverable(id)
		return
	}
	view, _ := d.sessionRuntimeView(id)
	now := d.clock.Wall()
	view.State.V = sessionmonitor.StateView{State: protocol.SessionStateRecoverable, Since: now, Updated: now, Sequence: view.State.V.Sequence + 1, Broadcast: true, Cause: "startup_recovery"}
	view.Live.V = false
	view.Epoch.V = "home:" + d.daemonInstanceID
	view.Revision.V++
	d.applyHomeView(id, view, "", nil)
	d.markSessionRecoverable(id)
}
