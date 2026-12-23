package daemon

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

func (r *monitorIndex) bindingOf(h *monitorHome) (protocol.SessionID, *monitorBinding) {
	session := h.sessionID()
	r.mu.Lock()
	defer r.mu.Unlock()
	if binding := r.sessions[session]; binding != nil && binding.monitor == h.monitor {
		return session, binding
	}
	return "", nil
}

func (h *monitorHome) ApplyView(view sessionmonitor.View) (bool, func()) {
	pausepoint.At(pausepoint.MonitorViewApplying + ":" + string(view.State.V.State))
	return h.apply(view, false)
}

func (h *monitorHome) ResolveConversation(view sessionmonitor.View) sessionmonitor.ConversationOutcome {
	pending := view.PendingConversation.V
	if h.daemon.monitors().copied(h.sessionID()) {
		if current := view.Conversation.V.NativeID; pending.Terminal != "" && current != "" && pending.NativeID != current {
			pausepoint.At(pausepoint.OutpostConversationApplied)
		}
		return sessionmonitor.ConversationOutcome{}
	}
	if pending.NativeID != "" && pending.Terminal == "" {
		pausepoint.At(pausepoint.ConversationReportReady)
	}
	if pending.NativeID != "" && pending.Terminal != "" {
		shown, _ := h.daemon.shownIn(pending.Terminal)
		held := h.daemon.store.GetSessionConversation(shown).NativeID
		if held != "" && held != pending.NativeID {
			pausepoint.At(pausepoint.ConversationDecision)
		}
	}
	if current, _ := h.monitor.PendingConversation(); current != pending {
		return sessionmonitor.ConversationOutcome{}
	}
	outcome := h.daemon.resolveMonitorConversation(h.sessionID(), pending, h.monitor)
	if outcome.Kind == sessionmonitor.OutcomeOpened || outcome.Kind == sessionmonitor.OutcomeShows {
		crashpoint.At("monitor-conversation-applied")
		pausepoint.At(pausepoint.ConversationMoveSaved)
	}
	return outcome
}

func (h *monitorHome) apply(view sessionmonitor.View, save bool) (bool, func()) {
	d := h.daemon
	r := d.monitors()
	if h.bridge != nil {
		r.outpostApplyMu.RLock()
		defer r.outpostApplyMu.RUnlock()
		if !h.bridge.Active() {
			return false, nil
		}
	}
	session, binding := r.bindingOf(h)
	if session == "" {
		if unbound := h.sessionID(); unbound != "" && view.Epoch.V != "" {
			if d.releaseMonitorHolds(r.releaseSessionHoldsUpTo(unbound, view.Epoch.V, view.Revision.V)) {
				d.announceCommitted()
			}
		}
		return true, nil
	}
	binding.lockCommit()
	if currentSession, currentBinding := r.bindingOf(h); currentSession != session || currentBinding != binding {
		binding.unlockCommit()
		if view.Epoch.V != "" {
			if d.releaseMonitorHolds(r.releaseSessionHoldsUpTo(session, view.Epoch.V, view.Revision.V)) {
				d.announceCommitted()
			}
		}
		return true, nil
	}
	previous := binding.applied
	if binding.copied {
		if previous.Epoch.V != view.Epoch.V || previous.Revision.V < view.Revision.V {
			binding.applied = view
			r.commitSnapshot(session, view)
			r.notifyViewsChanged()
		}
		_, holds := r.takeCommittedFacts(session, view.Epoch.V, view.Revision.V)
		binding.unlockCommit()
		if d.releaseMonitorHolds(holds) {
			d.announceCommitted()
		}
		if returnedInputMayPlace(previous, view) {
			d.placeReturned(session)
		}
		if compactingCloseMayPlace(previous, view) {
			d.kickCompactingClose(session)
		}
		return true, nil
	}
	if previous.Epoch.V == view.Epoch.V && previous.Revision.V >= view.Revision.V {
		_, holds := r.takeCommittedFacts(session, view.Epoch.V, view.Revision.V)
		binding.unlockCommit()
		if d.releaseMonitorHolds(holds) {
			d.announceCommitted()
		}
		return true, nil
	}
	if save {
		saved := binding.saved
		if saved.Epoch.V != view.Epoch.V || saved.Revision.V < view.Revision.V {
			var cost *sessionmonitor.CostSave
			if changed, durable, _ := sessionmonitor.CostChange(saved, view); changed {
				checkpoint := sessioncost.FromSourceTotals(view.CostInitialized.V, view.Cost.Entries)
				cost = &sessionmonitor.CostSave{Checkpoint: checkpoint, Durable: durable}
			}
			if err := (storeSaver{daemon: d}).SaveRuntime(session, saved, view, cost); err != nil {
				binding.unlockCommit()
				return false, nil
			}
			binding.saved = view
		}
	}
	linked, err := h.recordPullRequests(session, previous, view)
	if err != nil {
		h.catchUp(session, binding, err)
		holds := r.releaseSessionHolds(session)
		binding.unlockCommit()
		if d.releaseMonitorHolds(holds) {
			d.announceCommitted()
		}
		return false, nil
	}
	binding.applied = view
	r.commitSnapshot(session, view)
	d.syncSessionMonitorLiveness(session, view.State.V.State == protocol.SessionStateRecoverable || !view.Live.V)
	h.catchUp(session, binding, nil)
	committed, holds := r.takeCommittedFacts(session, view.Epoch.V, view.Revision.V)
	_, _, usageChanged := sessionmonitor.CostChange(previous, view)
	after := d.reactMonitorView(session, previous, view, committed, holds, linked, usageChanged)
	binding.unlockCommit()
	return true, after
}

type storeSaver struct{ daemon *Daemon }

func (s storeSaver) ReleaseSave(session protocol.SessionID, epoch string, revision uint64) func() {
	d := s.daemon
	if d == nil || session == "" {
		return nil
	}
	if d.releaseMonitorHolds(d.monitors().releaseSessionHoldsUpTo(session, epoch, revision)) {
		return d.announceCommitted
	}
	return nil
}

func (s storeSaver) SaveRuntime(session protocol.SessionID, saved, view sessionmonitor.View, cost *sessionmonitor.CostSave) error {
	pausepoint.At(pausepoint.MonitorRuntimeSaving + ":" + string(view.State.V.State))
	d := s.daemon
	if d.store.Get(session) == nil {
		return nil
	}
	_, copied, _ := d.store.SessionHost(session)
	runtime := runtimeStateOf(view)
	var bundle store.SessionRuntimeBundle
	if cost != nil {
		bundle.Cost = &store.SessionCostWrite{Checkpoint: cost.Checkpoint, Durable: cost.Durable}
	}
	var exitWrite *store.SessionExitWrite
	if exit := view.Exit.V; exit != nil && !sameExitScreen(exit, saved.Exit.V) {
		exitWrite = &store.SessionExitWrite{
			Screen: store.SessionExitScreen{
				SessionID: session, Text: exit.Text, Cols: exit.Cols, Rows: exit.Rows,
				ExitCode: exit.Code, ExitSignal: exit.Signal,
			},
			At: exit.At,
		}
		bundle.ExitScreen = exitWrite
	}
	if !sameFileReports(saved, view) {
		encoded := encodeFileReports(view)
		bundle.FileReports = &encoded
	}
	var facts []store.BusEvent
	if runtime != runtimeStateOf(saved) {
		bundle.Runtime = &runtime
		if !copied {
			facts = d.monitorRuntimeFacts(session, saved, view)
		}
	}
	onCommit := func(factSeqs []int64) {
		d.monitors().commitSnapshot(session, view)
		if len(factSeqs) > 0 {
			var token bus.HoldToken
			if d.eventBus != nil {
				token = d.eventBus.Hold(slices.Min(factSeqs))
			}
			d.monitors().noteCommittedFacts(session, view.Epoch.V, view.Revision.V, facts, token)
		}
	}
	_, _, err := d.store.SaveSessionRuntimeBundle(session, bundle, facts, stepclock.Process().Wall(), onCommit)
	if err != nil {
		if exitWrite != nil {
			d.logf("exit screen not kept: session=%s err=%v", session, err)
		}
		return err
	}
	if exitWrite != nil {
		d.logf("exit screen kept: session=%s code=%d signal=%q text_bytes=%d", session, exitWrite.Screen.ExitCode, exitWrite.Screen.ExitSignal, len(exitWrite.Screen.Text))
	}
	return nil
}

type savedFileReports struct {
	Sent   map[string]sessionmonitor.FileReport `json:",omitempty"`
	Edited map[string]sessionmonitor.FileReport `json:",omitempty"`
}

func sameFileReports(a, b sessionmonitor.View) bool {
	return maps.EqualFunc(a.SentFiles.Entries, b.SentFiles.Entries, sessionmonitor.FileReport.Same) &&
		maps.EqualFunc(a.EditedFiles.Entries, b.EditedFiles.Entries, sessionmonitor.FileReport.Same)
}

func encodeFileReports(view sessionmonitor.View) string {
	if len(view.SentFiles.Entries) == 0 && len(view.EditedFiles.Entries) == 0 {
		return ""
	}
	encoded, err := json.Marshal(savedFileReports{Sent: view.SentFiles.Entries, Edited: view.EditedFiles.Entries})
	if err != nil {
		return ""
	}
	return string(encoded)
}

func decodeFileReports(raw string) savedFileReports {
	var reports savedFileReports
	if raw != "" {
		_ = json.Unmarshal([]byte(raw), &reports)
	}
	return reports
}

func sameExitScreen(a, b *sessionmonitor.Exit) bool {
	return b != nil && a.Text == b.Text && a.Cols == b.Cols && a.Rows == b.Rows && a.Code == b.Code && a.Signal == b.Signal && a.At.Equal(b.At)
}

func (h *monitorHome) recordPullRequests(session protocol.SessionID, previous, view sessionmonitor.View) (bool, error) {
	inserted := false
	for id, link := range view.PullRequests.Entries {
		if sameLink(previous.PullRequests.Entries[id], link) {
			continue
		}
		crashpoint.At(crashBeforeLinkRecorded)
		fact := busFactJSON(FactSessionPullRequestChanged, string(session), sessionPullRequestFact{PRID: id})
		recorded, err := h.daemon.store.RecordSessionPullRequest(store.SessionPullRequestRecord{
			SessionID: session, PRID: id, Repository: link.Repository, Number: link.Number, URL: link.URL,
		}, stepclock.Process().Wall(), fact)
		if err != nil {
			return inserted, fmt.Errorf("pull request %s: %w", id, err)
		}
		if recorded {
			inserted = true
		}
	}
	return inserted, nil
}

func sameLink(a, b sessionmonitor.PullRequest) bool {
	return a.Repository == b.Repository && a.Number == b.Number && a.URL == b.URL
}

func encodePullRequests(links map[string]sessionmonitor.PullRequest) string {
	if len(links) == 0 {
		return ""
	}
	saved := make(map[string]sessionmonitor.PullRequest, len(links))
	for id, link := range links {
		saved[id] = sessionmonitor.PullRequest{Repository: link.Repository, Number: link.Number, URL: link.URL}
	}
	encoded, err := json.Marshal(saved)
	if err != nil {
		return ""
	}
	return string(encoded)
}

func decodePullRequests(raw string) map[string]sessionmonitor.PullRequest {
	if raw == "" {
		return nil
	}
	var links map[string]sessionmonitor.PullRequest
	_ = json.Unmarshal([]byte(raw), &links)
	return links
}

func storeTurnStamps(turn sessionmonitor.TurnStamps) store.TurnStamps {
	return store.TurnStamps{OpenedAt: turn.OpenedAt, SettledAt: turn.SettledAt, SnoozedUntil: turn.SnoozedUntil, AgentAt: turn.AgentAt, RequestedAt: turn.RequestedAt, CaptureAt: turn.CaptureAt}
}

func runtimeStateOf(view sessionmonitor.View) store.SessionRuntimeState {
	state, driver := view.State.V, view.RunRecord.V
	return store.SessionRuntimeState{
		Live: view.Live.V, State: state.State, Since: state.Since, Updated: state.Updated,
		Turn:                       storeTurnStamps(view.Turn.V),
		LastModelRequestAt:         view.LastModelRequestAt.V,
		Driver:                     store.AgentDriverReportCursor{PluginName: driver.Owner, RunID: driver.ID, Seq: driver.Sequence, Route: driver.Route},
		DriverMetadata:             driver.Note,
		DriverTranscript:           driver.Path,
		Branch:                     view.Branch.V,
		HarnessTitle:               view.HarnessTitle.V,
		LastSeen:                   view.LastSeen.V,
		PullRequests:               encodePullRequests(view.PullRequests.Entries),
		ConversationNativeID:       view.Conversation.V.NativeID,
		ConversationTranscriptPath: view.Conversation.V.TranscriptPath,
		ServerCompletion:           view.ServerCompletion.V,
		Background:                 encodeBackground(view.BackgroundReported.V, view.BackgroundTasks.V),
		NotificationStop:           view.NotificationStop.V,
		JudgedThrough:              view.JudgedThrough.V,
	}
}

func encodeBackground(reported bool, tasks []sessionmonitor.BackgroundTask) string {
	if !reported && len(tasks) == 0 {
		return ""
	}
	encoded, err := json.Marshal(sessionmonitor.Background{Reported: reported, Tasks: tasks})
	if err != nil {
		return ""
	}
	return string(encoded)
}

func decodeBackground(raw string) sessionmonitor.Background {
	var background sessionmonitor.Background
	if raw != "" {
		_ = json.Unmarshal([]byte(raw), &background)
	}
	return background
}

func encodePendingConversations(pending []sessionmonitor.SavedConversation) string {
	if len(pending) == 0 || pending[0].NativeID == "" {
		return ""
	}
	encoded, err := json.Marshal(pending)
	if err != nil {
		return ""
	}
	return string(encoded)
}

func decodePendingConversations(raw string) []sessionmonitor.SavedConversation {
	if raw == "" {
		return nil
	}
	var pending []sessionmonitor.SavedConversation
	if json.Unmarshal([]byte(raw), &pending) == nil {
		return pending
	}
	var legacy sessionmonitor.SavedConversation
	if json.Unmarshal([]byte(raw), &legacy) == nil && legacy.NativeID != "" {
		return []sessionmonitor.SavedConversation{legacy}
	}
	return nil
}

func (s storeSaver) MovePending(from, to protocol.SessionID, remaining, moved []sessionmonitor.SavedConversation) error {
	pending := map[protocol.SessionID]string{from: encodePendingConversations(remaining)}
	pending[to] = encodePendingConversations(moved)
	return s.daemon.store.SaveSessionPendingConversations(pending)
}
