package daemon

import (
	"context"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/bus"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

type monitorBinding struct {
	commitGate chan struct{}
	copied     bool
	monitor    *sessionmonitor.Monitor
	applied    sessionmonitor.View
	saved      sessionmonitor.View
	catchUp    stepclock.Timer
	retryDelay time.Duration
	replaced   []string
}

func newMonitorBinding(monitor *sessionmonitor.Monitor, initial sessionmonitor.View, copied bool) *monitorBinding {
	return &monitorBinding{
		commitGate: make(chan struct{}, 1),
		monitor:    monitor,
		applied:    initial,
		saved:      initial,
		copied:     copied,
	}
}

func (b *monitorBinding) lockCommit()   { b.commitGate <- struct{}{} }
func (b *monitorBinding) unlockCommit() { <-b.commitGate }

func (r *monitorIndex) bindLocked(id protocol.SessionID, monitor *sessionmonitor.Monitor, initial sessionmonitor.View, copied bool) *monitorBinding {
	if old := r.sessions[id]; old != nil {
		old.stopCatchUp()
	}
	binding := newMonitorBinding(monitor, initial, copied)
	r.sessions[id] = binding
	r.setSnapshot(id, initial)
	if monitor != nil {
		homeOf(monitor).bind(id)
	}
	return binding
}

func (r *monitorIndex) replacingRun(id protocol.SessionID, run string) (stillRunning func()) {
	r.mu.Lock()
	defer r.mu.Unlock()
	binding := r.sessions[id]
	if binding == nil || run == "" {
		return func() {}
	}
	binding.replaced = append(binding.replaced, run)
	return func() {
		r.mu.Lock()
		defer r.mu.Unlock()
		binding.replaced = slices.DeleteFunc(binding.replaced, func(held string) bool { return held == run })
	}
}

func (r *monitorIndex) runReplaced(id protocol.SessionID, run string) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.sessions[id] != nil && slices.Contains(r.sessions[id].replaced, run)
}

func (r *monitorIndex) copied(id protocol.SessionID) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.sessions[id] != nil && r.sessions[id].copied
}

type committedMonitorFacts struct {
	epoch    string
	revision uint64
	names    []string
	hold     bus.HoldToken
}

type monitorIndex struct {
	policyMu       sync.Mutex
	outpostApplyMu sync.RWMutex
	mu             sync.Mutex
	sessions       map[protocol.SessionID]*monitorBinding
	factsMu        sync.Mutex
	committedFacts map[protocol.SessionID][]committedMonitorFacts
	snapMu         sync.RWMutex
	committed      map[protocol.SessionID]sessionmonitor.View
	registry       *sessionmonitor.Registry
	viewsChanged   chan struct{}
}

func (r *monitorIndex) snapshot(id protocol.SessionID) (sessionmonitor.View, bool) {
	r.snapMu.RLock()
	view, ok := r.committed[id]
	r.snapMu.RUnlock()
	return view, ok
}

func (r *monitorIndex) setSnapshot(id protocol.SessionID, view sessionmonitor.View) {
	r.snapMu.Lock()
	r.committed[id] = view
	r.snapMu.Unlock()
}

func (r *monitorIndex) setSnapshotIfAbsent(id protocol.SessionID, view sessionmonitor.View) {
	r.snapMu.Lock()
	if _, exists := r.committed[id]; !exists {
		r.committed[id] = view
	}
	r.snapMu.Unlock()
}

func (r *monitorIndex) commitSnapshot(id protocol.SessionID, view sessionmonitor.View) {
	r.snapMu.Lock()
	if current, exists := r.committed[id]; exists && (current.Epoch.V != view.Epoch.V || view.Revision.V >= current.Revision.V) {
		r.committed[id] = view
	}
	r.snapMu.Unlock()
}

func (r *monitorIndex) deleteSnapshot(id protocol.SessionID) {
	r.snapMu.Lock()
	delete(r.committed, id)
	r.snapMu.Unlock()
}

func (r *monitorIndex) noteCommittedFacts(id protocol.SessionID, epoch string, revision uint64, facts []store.BusEvent, hold bus.HoldToken) {
	if len(facts) == 0 && hold == 0 {
		return
	}
	names := make([]string, len(facts))
	for i, fact := range facts {
		names[i] = fact.Name
	}
	r.factsMu.Lock()
	if r.committedFacts == nil {
		r.committedFacts = make(map[protocol.SessionID][]committedMonitorFacts)
	}
	r.committedFacts[id] = append(r.committedFacts[id], committedMonitorFacts{
		epoch:    epoch,
		revision: revision,
		names:    names,
		hold:     hold,
	})
	r.factsMu.Unlock()
}

func (r *monitorIndex) takeCommittedFacts(id protocol.SessionID, epoch string, revision uint64) ([]string, []bus.HoldToken) {
	r.factsMu.Lock()
	defer r.factsMu.Unlock()
	entries := r.committedFacts[id]
	if len(entries) == 0 {
		return nil, nil
	}
	var taken []string
	var holds []bus.HoldToken
	kept := entries[:0]
	for _, entry := range entries {
		if entry.epoch != epoch || entry.revision <= revision {
			taken = append(taken, entry.names...)
			if entry.hold != 0 {
				holds = append(holds, entry.hold)
			}
			continue
		}
		kept = append(kept, entry)
	}
	if len(kept) == 0 {
		delete(r.committedFacts, id)
	} else {
		r.committedFacts[id] = kept
	}
	return taken, holds
}

func (r *monitorIndex) takeAllCommittedHolds(id protocol.SessionID) []bus.HoldToken {
	r.factsMu.Lock()
	entries := r.committedFacts[id]
	delete(r.committedFacts, id)
	r.factsMu.Unlock()
	var holds []bus.HoldToken
	for _, entry := range entries {
		if entry.hold != 0 {
			holds = append(holds, entry.hold)
		}
	}
	return holds
}

func (r *monitorIndex) releaseSessionHolds(id protocol.SessionID) []bus.HoldToken {
	return r.releaseSessionHoldsUpTo(id, "", 0)
}

func (r *monitorIndex) releaseSessionHoldsUpTo(id protocol.SessionID, epoch string, revision uint64) []bus.HoldToken {
	r.factsMu.Lock()
	entries := r.committedFacts[id]
	var holds []bus.HoldToken
	for i := range entries {
		if entries[i].hold != 0 && (epoch == "" || (entries[i].epoch == epoch && entries[i].revision <= revision)) {
			holds = append(holds, entries[i].hold)
			entries[i].hold = 0
		}
	}
	r.factsMu.Unlock()
	return holds
}

func (d *Daemon) releaseMonitorHolds(holds []bus.HoldToken) bool {
	if d == nil || d.eventBus == nil || len(holds) == 0 {
		return false
	}
	released := false
	for _, tok := range holds {
		if d.eventBus.Release(tok) {
			released = true
		}
	}
	return released
}

func (d *Daemon) bindMonitorInitial(id protocol.SessionID, monitor *sessionmonitor.Monitor) {
	initial := monitor.Snapshot()
	initial.PullRequests.Entries = d.recordedLinks(id)
	copied := d.copiedSession(id)
	r := d.monitors()
	r.mu.Lock()
	r.bindLocked(id, monitor, initial, copied)
	r.mu.Unlock()
}

func (d *Daemon) monitors() *monitorIndex {
	d.monitorsOnce.Do(func() {
		d.monitorState = &monitorIndex{
			sessions:     make(map[protocol.SessionID]*monitorBinding),
			committed:    make(map[protocol.SessionID]sessionmonitor.View),
			viewsChanged: make(chan struct{}),
			registry:     sessionmonitor.NewRegistry(monitorHost{daemon: d}, d.monitorSaver()),
		}
	})
	return d.monitorState
}

func (r *monitorIndex) monitor(sessionID protocol.SessionID) *sessionmonitor.Monitor {
	r.mu.Lock()
	defer r.mu.Unlock()
	if binding := r.sessions[sessionID]; binding != nil {
		return binding.monitor
	}
	return nil
}

func (d *Daemon) sessionMonitor(sessionID protocol.SessionID) *sessionmonitor.Monitor {
	return d.monitors().monitor(sessionID)
}

func (r *monitorIndex) viewChanges() <-chan struct{} {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.viewsChanged
}

func (r *monitorIndex) notifyViewsChanged() {
	r.mu.Lock()
	defer r.mu.Unlock()
	close(r.viewsChanged)
	r.viewsChanged = make(chan struct{})
}

func (r *monitorIndex) each() map[protocol.SessionID]*sessionmonitor.Monitor {
	r.mu.Lock()
	defer r.mu.Unlock()
	monitors := make(map[protocol.SessionID]*sessionmonitor.Monitor, len(r.sessions))
	for id, binding := range r.sessions {
		if binding.monitor != nil {
			monitors[id] = binding.monitor
		}
	}
	return monitors
}

func (d *Daemon) startSessionMonitor(sessionID protocol.SessionID) *sessionmonitor.Monitor {
	return d.startSessionMonitorFrom(sessionID, "", nil)
}

func (d *Daemon) startSessionMonitorSeeded(seed *protocol.Session, fresh sessionmonitor.Evidence) *sessionmonitor.Monitor {
	monitor := d.startSessionMonitor(seed.ID)
	monitor.Restart(withSeed(d.monitorLaunch(seed.ID), seed), fresh)
	return monitor
}

func (d *Daemon) startSessionMonitorFrom(sessionID, previousID protocol.SessionID, candidate *sessionmonitor.Monitor) *sessionmonitor.Monitor {
	if d.sessionHost(sessionID) != "" {
		return nil
	}
	terminal := d.primaryTerminal(sessionID)
	conversation := d.store.GetSessionConversation(sessionID).NativeID
	anchor, linked := d.monitorAnchor(sessionID)
	if anchor != "" {
		terminal = anchor
	}
	if terminal == "" {
		return nil
	}
	var previous *sessionmonitor.Monitor
	if previousID != "" {
		previous = d.sessionMonitor(previousID)
	}
	r := d.monitors()
	start := func() sessionmonitor.Start {
		return sessionmonitor.Start{Session: sessionID, Terminal: terminal, Conversation: conversation, Linked: linked, Candidate: candidate, FreshCost: candidate != nil && candidate != previous,
			Launch: func() sessionmonitor.Launch { return d.monitorLaunch(sessionID) }, Policy: d.monitorPolicyFrom(d.monitorPolicySources(), sessionID)}
	}
	r.policyMu.Lock()
	bound := r.monitor(sessionID)
	monitor := bound
	reused := r.registry.Reuse(bound, start())
	r.policyMu.Unlock()
	if !reused {
		if bound != nil {
			bound.Stop()
		}
		var storedView sessionmonitor.View
		if candidate != nil {
			storedView = d.storedMonitorView(sessionID)
		}
		nextStart := start()
		nextStart.Saved = storedView
		pausepoint.At(pausepoint.MonitorStartBinding)
		r.policyMu.Lock()
		if r.monitor(sessionID) != bound {
			r.policyMu.Unlock()
			return d.startSessionMonitorFrom(sessionID, previousID, candidate)
		}
		monitor = r.registry.Start(bound, nextStart)
		if candidate != nil {
			pausepoint.At(pausepoint.ConversationCandidateStart)
		}
		var releasedHolds []bus.HoldToken
		r.mu.Lock()
		applied := monitor.Snapshot()
		if candidate != nil {
			applied = storedView
		}
		applied.PullRequests.Entries = d.recordedLinks(sessionID)
		r.bindLocked(sessionID, monitor, applied, d.copiedSession(sessionID))
		if previousID != sessionID {
			if old := r.sessions[previousID]; old != nil && old.monitor == monitor {
				old.stopCatchUp()
				delete(r.sessions, previousID)
				r.deleteSnapshot(previousID)
				releasedHolds = r.takeAllCommittedHolds(previousID)
			}
		}
		r.mu.Unlock()
		r.policyMu.Unlock()
		if d.releaseMonitorHolds(releasedHolds) {
			d.announceCommitted()
		}
	}
	monitor.SetTerminals(string(sessionID), d.terminals().Of(sessionID))
	d.reportTerminalTitle(sessionID)
	driver := monitor.RunRecord()
	if driver.ID != "" && driver.Route == "" {
		if route, ok := d.runRoute(harness.SessionFacts{Session: sessionID, Harness: d.agentOf(sessionID), Kind: d.kindOf(sessionID), Run: driver.ID, RunOwner: driver.Owner}); ok {
			monitor.ResolveRoute(driver.Owner, driver.ID, route)
		}
	}
	monitor.Arm()
	d.syncMonitorConversation(sessionID)
	if candidate == nil && previous != nil && previous != monitor {
		monitor.TakeUserSubmit(previous)
	}
	return monitor
}

func withSeed(launch sessionmonitor.Launch, seed *protocol.Session) sessionmonitor.Launch {
	launch.Branch = branchFromSession(seed)
	launch.State = seed.State
	launch.StateSince = protocol.Timestamp(seed.StateSince).Time()
	launch.StateUpdated = protocol.Timestamp(seed.StateUpdatedAt).Time()
	launch.LastModelRequestAt = protocol.Timestamp(protocol.Deref(seed.LastModelRequestAt)).Time()
	if launch.LastModelRequestAt.IsZero() {
		launch.LastModelRequestAt = launch.StateUpdated
	}
	launch.LastSeen = protocol.Timestamp(seed.LastSeen).Time()
	return launch
}

func (d *Daemon) monitorLaunch(sessionID protocol.SessionID) sessionmonitor.Launch {
	launch, _ := d.monitorLaunchWithRecords(sessionID)
	return launch
}

func (d *Daemon) monitorLaunchWithRecords(sessionID protocol.SessionID) (sessionmonitor.Launch, store.SessionRuntimeRecords) {
	session := d.store.Get(sessionID)
	if session == nil {
		return sessionmonitor.Launch{}, store.SessionRuntimeRecords{}
	}
	conversation := d.store.GetSessionConversation(sessionID)
	stamps := d.store.TurnStamps(sessionID)
	records := d.store.SessionRuntimeRecords(sessionID)
	launch := sessionmonitor.Launch{
		Known:              true,
		Agent:              session.Agent,
		Profile:            session.ProfileID,
		Lifetime:           d.lifetime(sessionID),
		StartedAt:          d.store.SessionLaunchedAt(sessionID),
		Directory:          session.Directory,
		Branch:             branchFromSession(session),
		HarnessTitle:       d.store.SessionLabels(sessionID).HarnessTitle,
		State:              session.State,
		StateSince:         protocol.Timestamp(session.StateSince).Time(),
		StateUpdated:       protocol.Timestamp(session.StateUpdatedAt).Time(),
		LastModelRequestAt: protocol.Timestamp(protocol.Deref(session.LastModelRequestAt)).Time(),
		Turn: sessionmonitor.TurnStamps{OpenedAt: stamps.OpenedAt, SettledAt: stamps.SettledAt, SnoozedUntil: stamps.SnoozedUntil,
			AgentAt: stamps.AgentAt, RequestedAt: stamps.RequestedAt, CaptureAt: stamps.CaptureAt},
		RunRecord:            d.driverInputFromRecord(sessionID),
		Conversation:         sessionmonitor.ConversationObservation{NativeID: conversation.NativeID, TranscriptPath: conversation.TranscriptPath},
		LastSeen:             protocol.Timestamp(session.LastSeen).Time(),
		PendingConversations: decodePendingConversations(records.PendingConversations),
		PullRequests:         decodePullRequests(records.PullRequests),
		ServerCompletion:     records.ServerCompletion,
		Background:           decodeBackground(records.Background),
		NotificationStop:     records.NotificationStop,
	}
	files := decodeFileReports(records.FileReports)
	launch.SentFiles, launch.EditedFiles = files.Sent, files.Edited
	if cost, err := d.store.SessionCostCheckpoint(sessionID); err == nil {
		launch.Cost = cost
	} else {
		d.logf("monitor cost: session=%s load failed: %v", sessionID, err)
	}
	if saved := d.store.GetSessionExitScreen(sessionID); saved != nil {
		launch.Exit = &sessionmonitor.Exit{Text: saved.Text, Cols: saved.Cols, Rows: saved.Rows, Code: saved.ExitCode,
			Signal: saved.ExitSignal, At: protocol.Timestamp(saved.ExitedAt).Time()}
	}
	return launch, records
}

func branchFromSession(session *protocol.Session) attngit.BranchInfo {
	return attngit.BranchInfo{Branch: protocol.Deref(session.Branch), IsWorktree: protocol.Deref(session.IsWorktree),
		MainRepo: protocol.Deref(session.MainRepo), Repository: protocol.Deref(session.Repository), Origin: protocol.Deref(session.RepositoryOrigin)}
}

func (d *Daemon) driverInputFromRecord(session protocol.SessionID) sessionmonitor.RunRecord {
	cursor := d.store.GetAgentDriverRun(session)
	return sessionmonitor.RunRecord{Owner: cursor.PluginName, ID: cursor.RunID, Sequence: cursor.Seq, Route: cursor.Route,
		Note: d.store.GetAgentMetadata(session), Path: d.store.GetAgentDriverTranscriptPath(session)}
}

func (d *Daemon) forgetMonitor(sessionID protocol.SessionID) {
	d.compactions.forget(sessionID)
	r := d.monitors()
	monitor := r.monitor(sessionID)
	if monitor != nil {
		monitor.Forget()
	}
	r.policyMu.Lock()
	r.mu.Lock()
	binding := r.sessions[sessionID]
	if binding != nil {
		binding.stopCatchUp()
		delete(r.sessions, sessionID)
	}
	holds := r.takeAllCommittedHolds(sessionID)
	r.mu.Unlock()
	r.deleteSnapshot(sessionID)
	r.policyMu.Unlock()
	if d.releaseMonitorHolds(holds) {
		d.announceCommitted()
	}
	if binding != nil && binding.monitor != monitor {
		binding.monitor.Forget()
	}
}

type monitorHost struct{ daemon *Daemon }

func (h monitorHost) Go(name string, fn func()) bool { return h.daemon.life.Go(name, fn) }
func (h monitorHost) Do(name string, fn func()) bool { return h.daemon.life.Do(name, fn) }
func (h monitorHost) AfterFunc(name string, delay time.Duration, fn func()) stepclock.Timer {
	return h.daemon.life.AfterFunc(h.daemon.clock, name, delay, fn)
}
func (h monitorHost) Clock() *stepclock.Clock         { return h.daemon.clock }
func (h monitorHost) Context() context.Context        { return h.daemon.life.Context() }
func (h monitorHost) Done() <-chan struct{}           { return h.daemon.life.Done() }
func (h monitorHost) Ended() bool                     { return h.daemon.life.Ended() }
func (h monitorHost) Logf(format string, args ...any) { h.daemon.logf(format, args...) }
func (h monitorHost) Debug() bool                     { return h.daemon.debugLogging }
func (h monitorHost) HomeFor(monitor *sessionmonitor.Monitor) sessionmonitor.Home {
	return &monitorHome{daemon: h.daemon, monitor: monitor}
}
func (h monitorHost) Classify(ctx context.Context, request sessionmonitor.ClassifyRequest) (string, error) {
	return h.daemon.runClassifier(ctx, request.Session, request.Profile, request.Agent, request.Directory, request.Text, request.Timeout)
}
func (h monitorHost) ReadBranch(ctx context.Context, directory string) (*attngit.BranchInfo, error) {
	return h.daemon.readBranchInfo(ctx, gitTask{Kind: gitTaskSessionIdentity, Lane: gitDeferred}, directory)
}

func (h monitorHost) ReadScreen(ctx context.Context, terminal harness.TerminalID) (string, error) {
	text, err := h.daemon.readTerminalText(ctx, protocol.TerminalReadTextMessage{TerminalID: terminal, Mode: protocol.TerminalReadModeScreen})
	return text.Text, err
}

type monitorHome struct {
	bridge  *bridgeSession
	host    string
	daemon  *Daemon
	monitor *sessionmonitor.Monitor
	session atomic.Value
}

func homeOf(monitor *sessionmonitor.Monitor) *monitorHome { return monitor.Home().(*monitorHome) }

func (h *monitorHome) bind(sessionID protocol.SessionID) {
	h.session.Store(sessionID)
	h.monitor.Bind(string(sessionID))
}

func (h *monitorHome) sessionID() protocol.SessionID {
	id, _ := h.session.Load().(protocol.SessionID)
	return id
}

func (h monitorHost) LiveTerminals(ctx context.Context) map[harness.TerminalID]struct{} {
	return h.daemon.localLiveTerminals(ctx)
}

func (h monitorHost) ViewOwner(terminal harness.TerminalID) string {
	session, _ := h.daemon.shownIn(terminal)
	return string(session)
}

func (h monitorHost) Input(ctx context.Context, terminal harness.TerminalID, data []byte) error {
	if h.daemon.ptyBackend == nil {
		return errNoPTYBackend
	}
	return h.daemon.ptyBackend.Input(ctx, terminal, data)
}

func (h monitorHost) PlaceInput(ctx context.Context, terminal harness.TerminalID, data []byte, within time.Duration) error {
	if h.daemon.ptyBackend == nil {
		return errNoPTYBackend
	}
	return h.daemon.ptyBackend.PlaceInput(ctx, terminal, data, within)
}

func (h monitorHost) Conversation(facts harness.SessionFacts) harness.Conversation {
	facts.Kind = h.daemon.kindOf(facts.Session)
	conversation := h.daemon.conversationFor(facts)
	if facts.Lifetime == harness.InServer || facts.RunOwner == "" || facts.Run == "" || facts.Route != "direct" || facts.Conversation == "" {
		return conversation
	}
	return pluginCompaction{Conversation: conversation, ledger: &h.daemon.compactions, session: facts.Session,
		target: pluginCompactTarget{Plugin: facts.RunOwner, Run: facts.Run, Conversation: facts.Conversation}}
}

type pluginCompaction struct {
	harness.Conversation
	ledger  *compactionLedger
	session protocol.SessionID
	target  pluginCompactTarget
}

func (c pluginCompaction) Compact(ctx context.Context, in harness.Input) harness.Custody {
	if !c.ledger.bindPlugin(c.session, in.ID, c.target) {
		return harness.Custody{Reason: "the compact request is no longer pending"}
	}
	custody := c.Conversation.Compact(ctx, in)
	if custody.Outcome != harness.Taken && (custody.Outcome != harness.Deferred || !custody.Uncertain) {
		c.ledger.unbindPlugin(c.session, in.ID, c.target)
	}
	return custody
}

func (h monitorHost) Adapter(session harness.SessionID, agent harness.ID) harness.Adapter {
	return h.daemon.adapterOf(agent, h.daemon.kindOf(session))
}

func (h monitorHost) LocateTranscript(ref harness.ConversationRef) string {
	return h.daemon.conversationsOf(ref).Locate(ref)
}

func (h monitorHost) NoteKey(terminal harness.TerminalID, at time.Time) {
	h.daemon.terminals().noteKey(terminal, at)
}

func (h monitorHost) LastKey(terminal harness.TerminalID) time.Time {
	return h.daemon.terminals().lastKeyOf(terminal)
}

func (h monitorHost) EnqueueTitle(monitor *sessionmonitor.Monitor, conversation, source string) error {
	return h.daemon.enqueueSessionTitle(monitor, conversation, source)
}

func (d *Daemon) kickMonitorTerminals() {
	if !d.monitorTerminalsDirty.CompareAndSwap(false, true) {
		return
	}
	d.life.Go("pushMonitorTerminals", func() {
		d.monitorTerminalsDirty.Store(false)
		for sessionID, monitor := range d.monitors().each() {
			if d.store.Get(sessionID) == nil {
				r := d.monitors()
				r.mu.Lock()
				binding := r.sessions[sessionID]
				copied := binding != nil && binding.copied
				r.mu.Unlock()
				if copied {
					if _, pending := monitor.PendingConversation(); pending {
						continue
					}
					d.forgetMonitor(sessionID)
					continue
				}
			}
			monitor.SetTerminals(string(sessionID), d.terminals().Of(sessionID))
		}
	})
}

func (d *Daemon) monitorSaver() sessionmonitor.Saver {
	if d.store == nil {
		return nil
	}
	return storeSaver{daemon: d}
}

func (d *Daemon) recordedLinks(sessionID protocol.SessionID) map[string]sessionmonitor.PullRequest {
	records := d.store.ListSessionPullRequests(sessionID)
	if len(records) == 0 {
		return nil
	}
	links := make(map[string]sessionmonitor.PullRequest, len(records))
	for _, record := range records {
		links[record.PRID] = sessionmonitor.PullRequest{Repository: record.Repository, Number: record.Number, URL: record.URL}
	}
	return links
}
