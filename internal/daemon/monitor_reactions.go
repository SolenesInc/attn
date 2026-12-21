package daemon

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) monitorRuntimeFacts(session protocol.SessionID, previous, view sessionmonitor.View) []store.BusEvent {
	var facts []store.BusEvent
	if previous.Live.V != view.Live.V {
		facts = append(facts, sessionRuntimeFact(FactSessionLiveChanged, session, view, ""))
	}
	if previous.HarnessTitle.V != view.HarnessTitle.V && d.store.SessionLabels(session).UserLabel == "" {
		facts = append(facts, sessionRuntimeFact(FactSessionRenamed, session, view, ""))
	}
	if previous.Branch.V != view.Branch.V {
		facts = append(facts, sessionRuntimeFact(FactSessionBranchChanged, session, view, ""))
	}
	state, turn := view.State.V, view.Turn.V
	stateChanged := state.Sequence != previous.State.V.Sequence
	if view.LastModelRequestAt.V != previous.LastModelRequestAt.V && !stateChanged {
		facts = append(facts, sessionRuntimeFact(FactSessionModelRequestStarted, session, view, ""))
	}
	broadcast := view.RunRecord.V.Path != previous.RunRecord.V.Path
	if stateChanged && !state.Quiet {
		broadcast = broadcast || state.Broadcast
	}
	if !stateChanged && (turn != previous.Turn.V || view.AutoSettle.V != previous.AutoSettle.V || state.Reason != previous.State.V.Reason) || userRunBegan(previous, view) {
		broadcast = true
	}
	if settler := settledBy(previous.Turn.V, turn); settler != "" {
		facts = append(facts, sessionRuntimeFact(FactSessionStateChanged, session, view, settler))
	} else if broadcast {
		facts = append(facts, sessionRuntimeFact(FactSessionStateChanged, session, view, ""))
	}
	return facts
}

func userRunBegan(previous, view sessionmonitor.View) bool {
	return view.UserRun.V && !previous.UserRun.V
}

func hasCommittedFact(names []string, name string) bool {
	for _, existing := range names {
		if existing == name {
			return true
		}
	}
	return false
}

func (d *Daemon) reactMonitorView(session protocol.SessionID, previous, view sessionmonitor.View, committed []string, holds []bus.HoldToken, linked, usageChanged bool) func() {
	pausepoint.At(pausepoint.MonitorViewReacting + ":" + string(view.State.V.State))
	if previous.Branch.V != view.Branch.V {
		d.logf("Branch changed: session=%s branch=%s isWorktree=%v", session, view.Branch.V.Branch, view.Branch.V.IsWorktree)
	}
	d.reactFileReports(session, previous, view)
	afterAttention := d.observeAttention(session, previous, view)
	state, turn := view.State.V, view.Turn.V
	stateChanged := state.Sequence != previous.State.V.Sequence
	if previous.FirstReportAt.V.IsZero() && !view.FirstReportAt.V.IsZero() {
		d.noteLaunchStarted(session)
	}
	if turn.OpenedAt.After(previous.Turn.V.OpenedAt) || (stateChanged && attention.OpensTurn(state.State) && turn.SnoozedUntil.IsZero()) {
		d.enqueueSessionActivity(session)
	}
	if returnedInputMayPlace(previous, view) {
		d.placeReturned(session)
	}
	if compactingCloseMayPlace(previous, view) {
		d.kickCompactingClose(session)
	}
	if (stateChanged && !state.Quiet) || overtimeBegan(previous, view) {
		d.kickSessionInbox(session, string(state.State))
	}
	if becamePromptReadyByReason(previous, view) || harnessJustStarted(previous, view) || initialPromptTaken(previous, view) || previous.RunRecord.V.ID != view.RunRecord.V.ID || previous.Conversation.V.NativeID != view.Conversation.V.NativeID {
		d.kickSessionInboxAddresses(session)
	}

	var ephemeral []bus.Event
	for _, fact := range d.monitorRuntimeFacts(session, previous, view) {
		if !hasCommittedFact(committed, fact.Name) {
			ephemeral = append(ephemeral, bus.Event{Name: fact.Name, Subject: fact.Subject, Payload: json.RawMessage(fact.Payload)})
		}
	}
	if previous.TerminalTitle.V != view.TerminalTitle.V {
		ephemeral = append(ephemeral, bus.Event{Name: FactSessionTitleChanged, Subject: string(session)})
	}
	if view.AssistantWindow.V != previous.AssistantWindow.V {
		ephemeral = append(ephemeral, bus.Event{Name: FactSessionAssistantWindowChanged, Subject: string(session)})
	}

	d.coalesceSnapshots(func() {
		released := d.releaseMonitorHolds(holds)
		if len(committed) > 0 || linked || released {
			d.announceCommitted()
		}
		if usageChanged {
			d.publishSessionCostChanged(session)
		}
		if len(ephemeral) > 0 {
			d.publishFacts(ephemeral)
		}
	})

	var exitToReact *sessionmonitor.Exit
	if exit := view.Exit.V; exit != nil && !exit.Held && !sameAppliedExit(exit, previous.Exit.V) {
		copied := *exit
		exitToReact = &copied
	}
	if afterAttention == nil && exitToReact == nil {
		return nil
	}
	return func() {
		if afterAttention != nil {
			afterAttention()
		}
		if exitToReact != nil {
			d.reactSessionExit(session, *exitToReact)
		}
	}
}

func settledBy(previous, turn sessionmonitor.TurnStamps) sessionmonitor.Settler {
	if !previous.OpenedAt.After(previous.SettledAt) || !turn.SettledAt.After(previous.SettledAt) {
		return ""
	}
	return turn.SettledBy
}

func sameAppliedExit(a, b *sessionmonitor.Exit) bool {
	if b != nil && (b.Terminal != "" || b.LifecycleID != "") {
		return sessionmonitor.SameExit(a, b)
	}
	return sameExitScreen(a, b)
}

func returnedInputMayPlace(previous, view sessionmonitor.View) bool {
	return view.State.V.Sequence != previous.State.V.Sequence || becamePromptReadyByReason(previous, view) || harnessJustStarted(previous, view) || initialPromptTaken(previous, view)
}

func overtimeBegan(previous, view sessionmonitor.View) bool {
	return !previous.Overtime.V.Began() && view.Overtime.V.Began()
}

func initialPromptTaken(previous, view sessionmonitor.View) bool {
	return previous.InitialPromptOwed.V && !view.InitialPromptOwed.V
}

func harnessJustStarted(previous, view sessionmonitor.View) bool {
	return previous.AwaitingHarness.V && !view.AwaitingHarness.V
}

func conversationBecameKnown(previous, view sessionmonitor.View) bool {
	return previous.Conversation.V.NativeID == "" && view.Conversation.V.NativeID != ""
}

func compactingCloseMayPlace(previous, view sessionmonitor.View) bool {
	return view.State.V.Sequence != previous.State.V.Sequence || becamePromptReadyByReason(previous, view) || conversationBecameKnown(previous, view)
}

func becamePromptReadyByReason(previous, view sessionmonitor.View) bool {
	before, now := previous.State.V, view.State.V
	return now.Sequence == before.Sequence && !sessionmonitor.PromptReady(before.State, before.Reason) && sessionmonitor.PromptReady(now.State, now.Reason)
}

func (d *Daemon) reactFileReports(session protocol.SessionID, previous, view sessionmonitor.View) {
	host := d.sessionHost(session)
	var sentWhileBridged []string
	for path, report := range view.SentFiles.Entries {
		if previous.SentFiles.Entries[path].Same(report) {
			continue
		}
		if report.AwayFromHome {
			d.store.CatchUpFileActivity(d.sentFileActivity(session, host, path, report.At))
		} else {
			sentWhileBridged = append(sentWhileBridged, path)
		}
	}
	profileID := ""
	profileLoaded := false
	for path, report := range view.EditedFiles.Entries {
		if previous.EditedFiles.Entries[path].Same(report) {
			continue
		}
		if !profileLoaded {
			profileID = d.fileActivityProfileID(session)
			profileLoaded = true
		}
		activity := store.FileActivity{ProfileID: profileID, Host: d.machineFor(host).ID(), Path: path, Source: store.FileActivitySourceEdited, SessionID: session, At: report.At}
		if report.AwayFromHome {
			d.store.CatchUpFileActivity(activity)
		} else {
			d.store.RecordFileActivity(activity)
			d.liveDocEdited(session, path)
		}
	}
	for _, path := range sentWhileBridged {
		d.receiveSentFile(session, path, view.SentFiles.Entries[path].At)
	}
}
