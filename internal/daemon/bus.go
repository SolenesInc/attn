package daemon

import (
	"bytes"
	"encoding/json"
	"strconv"
	"sync"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const (
	FactSessionRegistered             = "session.registered"
	FactArtifactChanged               = "artifact.changed"
	FactSessionReregistered           = "session.reregistered"
	FactSessionStateChanged           = "session.state.changed"
	FactSessionLaunchChanged          = "session.launch.changed"
	FactSessionModelRequestStarted    = "session.model_request.started"
	FactSessionTitleChanged           = "session.title.changed"
	FactSessionRenamed                = "session.renamed"
	FactSessionUnregistered           = "session.unregistered"
	FactSessionClosed                 = "session.closed"
	FactSessionAssistantWindowChanged = "session.assistant_window.changed"
	FactSessionRespawned              = "session.respawned"
	FactSessionPTYResized             = "session.pty.resized"
	FactSessionTerminated             = "session.terminated"
	FactSessionBranchChanged          = "session.branch.changed"
	FactSessionReconciled             = "session.reconciled"
	FactSessionPTYExited              = "session.pty.exited"
	FactSessionCapChanged             = "session.cap.changed"
	FactSessionActivityChanged        = "session.activity.changed"
	FactSessionCostChanged            = "session.cost.changed"
	FactSessionTerminalBuildChanged   = "session.terminal_build.changed"
	FactSessionConversationChanged    = "session.conversation.changed"
	FactSessionPullRequestChanged     = "session.pull_request.changed"
	FactSessionLiveChanged            = "session.live.changed"

	FactWorktreeSessionsRemoved = "worktree.sessions.removed"

	FactProfileCreated            = "profile.created"
	FactProfileRenamed            = "profile.renamed"
	FactProfileDeleted            = "profile.deleted"
	FactProfileArrangementChanged = "profile.arrangement.changed"

	FactPRAppeared       = "pr.appeared"
	FactPRUpdated        = "pr.updated"
	FactPRDisappeared    = "pr.disappeared"
	FactPRMuteChanged    = "pr.mute.changed"
	FactPRVisited        = "pr.visited"
	FactPRHeatChanged    = "pr.heat.changed"
	FactPRDetailsChanged = "pr.details.changed"

	FactWorktreeCreated      = "worktree.created"
	FactWorktreeDeleted      = "worktree.deleted"
	FactWorktreeStateChanged = "worktree.state.changed"
	FactWorktreeSwept        = "worktree.swept"

	FactGitOperationStarted  = "git.operation.started"
	FactGitOperationFinished = "git.operation.finished"

	FactRateLimited = "ratelimit.hit"

	FactGitHubHostAdded   = "github.host.added"
	FactGitHubHostRemoved = "github.host.removed"

	FactRepoMuteChanged   = "repo.mute.changed"
	FactAuthorMuteChanged = "author.mute.changed"

	FactPluginInstalled        = "plugin.installed"
	FactPluginUninstalled      = "plugin.uninstalled"
	FactPluginPriorityChanged  = "plugin.priority.changed"
	FactPluginConnected        = "plugin.connected"
	FactPluginDisconnected     = "plugin.disconnected"
	FactPluginHealthChanged    = "plugin.health.changed"
	FactPluginDriverRegistered = "plugin.driver.registered"

	FactOutpostChanged = "outpost.changed"
	FactUpdateChanged  = "update.changed"
	FactSettingChanged = "setting.changed"
	FactBackupWritten  = "backup.written"

	FactNotificationCreated = "notification.created"
	FactNotificationRead    = "notification.read"

	FactDelegationPreferencesChanged = "delegation.preferences.changed"

	FactAutomationChanged = "automation.changed"
	FactTaskChanged       = "task.changed"

	FactAskOpened       = "ask.opened"
	FactAskClosed       = "ask.closed"
	FactAskAmended      = "ask.amended"
	FactAskCommandEnded = "ask.command.ended"

	FactVentChanged = "vent.changed"

	FactPhonesChanged = "phones.changed"

	FactSendersChanged = "senders.changed"

	FactDocumentChanged              = "document.changed"
	FactDocumentCollectionRemoved    = "document.collection.removed"
	FactDocumentCollectionRedeclared = "document.collection.redeclared"

	FactSeedWaitViewChanged = "seed.wait_view.changed"

	FactCrewRegistered         = "crew.registered"
	FactCrewBound              = "crew.bound"
	FactCrewReleased           = "crew.released"
	FactCrewUpdated            = "crew.updated"
	FactBotChanged             = "bot.changed"
	FactQuickCaptureRead       = "quick_capture.read"
	FactSeedAuthorizationTyped = "seed_authorization.typed"
	FactInboxRingReturned      = "inbox.ring_returned"
	FactBackgroundLaunch       = "session.background.launch"
)

var CompactableFacts = []string{FactSessionTitleChanged, FactDocumentChanged, FactDocumentCollectionRemoved, FactDocumentCollectionRedeclared, FactSessionAssistantWindowChanged}

type projection struct {
	filter bus.Filter
	apply  func(*Daemon, bus.Event)
}

var (
	wireProjectionsOnce  sync.Once
	wireProjectionsTable []projection
)

func wireProjections() []projection {
	wireProjectionsOnce.Do(func() { wireProjectionsTable = buildWireProjections() })
	return wireProjectionsTable
}

func buildWireProjections() []projection {
	return []projection{
		{filter: bus.Filter{FactOutpostChanged}, apply: func(d *Daemon, _ bus.Event) { d.projectOutpostsUpdated() }},
		{filter: bus.Filter{FactOutpostChanged, FactWorktreeCreated, FactWorktreeDeleted, FactCrewUpdated, FactSettingChanged}, apply: func(d *Daemon, ev bus.Event) {
			if ev.Name != FactSettingChanged || ev.Subject == setting.GardenTenderResume.Key {
				d.projectWakeChecks()
			}
		}},
		{filter: bus.Filter{FactUpdateChanged}, apply: func(d *Daemon, _ bus.Event) { d.projectUpdateRun() }},
		{filter: bus.Filter{FactCrewRegistered, FactCrewUpdated, FactAutomationChanged}, apply: func(d *Daemon, _ bus.Event) {
			d.projectHomePaths()
		}},
		{filter: bus.Filter{FactQuickCaptureRead}, apply: func(d *Daemon, ev bus.Event) {
			var scope struct {
				ProfileID string `json:"profile_id"`
				ReadAt    string `json:"read_at"`
			}
			if err := ev.Decode(&scope); err != nil {
				d.logf("quick capture projection: %v", err)
				return
			}
			message := protocol.QuickCaptureReadMessage{ProfileID: scope.ProfileID, Event: protocol.EventQuickCaptureRead, CaptureID: ev.Subject, ReadAt: scope.ReadAt}
			d.wsHub.PublishToMatching(func(client *wsClient) bool {
				return client.isTrustedAppClient() && client.selectedProfile() == scope.ProfileID
			}, message)
		}},
		{filter: bus.Filter{FactInboxRingReturned}, apply: func(d *Daemon, ev bus.Event) { d.projectReturnedRing(ev) }},
		{
			filter: bus.Filter{FactSessionStateChanged, FactSessionTitleChanged, FactSessionLaunchChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionStateChangedEvent(ev) },
		},
		{
			filter: bus.Filter{FactSessionRegistered},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectSessionEvent(protocol.EventSessionRegistered, protocol.SessionID(ev.Subject))
				if d.crewMemberBoundTo(protocol.SessionID(ev.Subject)) != "" {
					d.projectCrewRoster()
				}
				d.projectGardenSeeds()
			},
		},
		{
			filter: bus.Filter{FactSessionCapChanged, FactSessionModelRequestStarted},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionStateChangedEvent(ev) },
		},
		{
			filter: bus.Filter{FactSessionActivityChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionStateChanged(protocol.SessionID(ev.Subject)) },
		},
		{
			filter: bus.Filter{FactSessionCostChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionStateChanged(protocol.SessionID(ev.Subject)) },
		},
		{
			filter: bus.Filter{FactSessionTerminalBuildChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionStateChanged(protocol.SessionID(ev.Subject)) },
		},
		{
			filter: bus.Filter{FactSessionConversationChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionStateChanged(protocol.SessionID(ev.Subject)) },
		},
		{
			filter: bus.Filter{
				FactSessionRegistered,
				FactSessionReregistered,
				FactSessionRespawned,
				FactSessionPTYExited,
				FactSessionConversationChanged,
				FactSessionLiveChanged,
				FactSessionClosed,
			},
			apply: func(d *Daemon, ev bus.Event) { d.projectSharedConversations(protocol.SessionID(ev.Subject)) },
		},
		{
			filter: bus.Filter{FactSessionPullRequestChanged},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectSessionStateChanged(protocol.SessionID(ev.Subject))
			},
		},
		{
			filter: bus.Filter{FactSessionReregistered, FactSessionRenamed},
			apply: func(d *Daemon, ev bus.Event) {
				if ev.Name == FactSessionRenamed {
					d.projectSessionStateChangedEvent(ev)
					return
				}
				d.projectSessionEvent(protocol.EventSessionStateChanged, protocol.SessionID(ev.Subject))
			},
		},
		{
			filter: bus.Filter{FactSessionAssistantWindowChanged},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectSessionMessagesChanged(protocol.SessionID(ev.Subject))
			},
		},
		{
			filter: bus.Filter{FactSessionUnregistered},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectSessionUnregistered(ev)
				d.projectGardenSeeds()
			},
		},
		{
			filter: bus.Filter{FactSessionRegistered, FactSessionReregistered, FactSessionUnregistered},
			apply:  func(d *Daemon, ev bus.Event) { d.projectDelegatesBelow(protocol.SessionID(ev.Subject)) },
		},
		{
			filter: bus.Filter{FactSessionRespawned},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectSessionRespawned(ev)
				d.projectGardenSeeds()
			},
		},
		{
			filter: bus.Filter{FactSessionPTYResized},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionPTYResized(ev) },
		},
		{
			filter: bus.Filter{
				FactSessionTerminated,
				FactSessionBranchChanged,
				FactSessionReconciled,
				FactWorktreeSessionsRemoved,
			},
			apply: func(d *Daemon, _ bus.Event) { d.projectSessionsUpdated() },
		},
		{
			filter: bus.Filter{FactProfileCreated, FactProfileRenamed, FactProfileDeleted, FactProfileArrangementChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectProfilesChanged() },
		},
		{
			filter: bus.Filter{FactProfileArrangementChanged, FactProfileDeleted, FactSessionRegistered, FactSessionClosed, FactSessionUnregistered, FactWorktreeSessionsRemoved},
			apply:  func(d *Daemon, _ bus.Event) { d.projectTerminalBindings() },
		},
		{
			filter: bus.Filter{FactProfileArrangementChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectProfileArrangementChanged(ev) },
		},
		{
			filter: bus.Filter{factConversationKeptChanged},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectKeptConversationsChanged(ev)
			},
		},
		{
			filter: bus.Filter{factConversationKeptChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectGardenSeeds() },
		},
		{
			filter: bus.Filter{FactDocumentChanged, FactDocumentCollectionRemoved, FactDocumentCollectionRedeclared},
			apply: func(d *Daemon, ev bus.Event) {
				if isGardenSeedsFact(ev.Subject) {
					d.projectGardenSeeds()
				}
				if isGardenBedsFact(ev.Subject) {
					d.projectGardenBeds()
					d.projectGardenSeeds()
				}
			},
		},
		{
			filter: bus.Filter{FactSeedAuthorizationTyped},
			apply:  func(d *Daemon, _ bus.Event) { d.projectGardenSeeds() },
		},
		{
			filter: bus.Filter{"garden.seed.*"},
			apply: func(d *Daemon, _ bus.Event) {
				d.projectGardenUnchanged()
			},
		},
		{
			filter: bus.Filter{"crew.*"},
			apply:  func(d *Daemon, _ bus.Event) { d.projectCrewRoster() },
		},
		{
			filter: bus.Filter{FactBotChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectBots() },
		},
		{
			filter: bus.Filter{"pr.*"},
			apply:  func(d *Daemon, _ bus.Event) { d.projectPRsUpdated() },
		},
		{
			filter: bus.Filter{FactRepoMuteChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectRepoStatesUpdated() },
		},
		{
			filter: bus.Filter{FactAuthorMuteChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectAuthorStatesUpdated() },
		},
		{
			filter: bus.Filter{FactSessionPTYExited},
			apply:  func(d *Daemon, ev bus.Event) { d.projectSessionPTYExited(ev) },
		},
		{
			filter: bus.Filter{FactWorktreeStateChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectWorktreeStateChanged(ev) },
		},
		{
			filter: bus.Filter{FactWorktreeSwept},
			apply:  func(d *Daemon, ev bus.Event) { d.projectWorktreeSwept(ev) },
		},
		{
			filter: bus.Filter{FactSessionClosed},
			apply:  projectSessionClosed,
		},
		{
			filter: bus.Filter{FactGitOperationStarted, FactGitOperationFinished},
			apply:  func(d *Daemon, ev bus.Event) { d.projectGitOperation(ev) },
		},
		{
			filter: bus.Filter{FactRateLimited},
			apply:  func(d *Daemon, ev bus.Event) { d.projectRateLimited(ev) },
		},
		{
			filter: bus.Filter{"github.host.*"},
			apply:  func(d *Daemon, _ bus.Event) { d.projectGitHubHostsUpdated() },
		},
		{
			filter: pluginConfigFacts,
			apply:  func(d *Daemon, _ bus.Event) { d.projectPluginsUpdated() },
		},
		{
			filter: bus.Filter{FactBackupWritten},
			apply:  func(d *Daemon, _ bus.Event) { d.projectSettingsUpdated("") },
		},
		{
			filter: bus.Filter{FactSettingChanged, FactPluginDriverRegistered, FactPluginDisconnected, FactPluginHealthChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectHarnessCatalog() },
		},
		{
			filter: bus.Filter{FactSettingChanged},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectSettingsUpdated(ev.Subject)
				if settingShapesCrewLaunch(ev.Subject) {
					d.projectCrewRoster()
				}
				if ev.Subject == setting.GardenV2Enabled.Key {
					d.projectGardenBeds()
					d.projectGardenSeeds()
				}
				switch ev.Subject {
				case setting.BotsEnabled.Key, setting.ChatAgentsEnabled.Key, setting.ModulesEnabled.Key:
					d.projectBots()
				}
			},
		},
		{
			filter: bus.Filter{"notification.*"},
			apply:  func(d *Daemon, _ bus.Event) { d.projectNotificationsUpdated() },
		},
		{
			filter: bus.Filter{FactSeedWaitViewChanged},
			apply:  func(d *Daemon, ev bus.Event) { d.projectWaitViewChanged(ev.Subject) },
		},
		{
			filter: bus.Filter{FactDelegationPreferencesChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectDelegationPreferencesChanged() },
		},
		{
			filter: bus.Filter{FactAutomationChanged},
			apply: func(d *Daemon, ev bus.Event) {
				id, err := strconv.Atoi(ev.Subject)
				if err == nil {
					d.projectAutomationsChanged(id)
				}
			},
		},
		{
			filter: bus.Filter{FactTaskChanged},
			apply: func(d *Daemon, ev bus.Event) {
				d.projectTasksChanged(ev)
			},
		},
		{
			filter: bus.Filter{FactAskOpened, FactAskAmended, FactAskClosed, FactAskCommandEnded},
			apply:  func(d *Daemon, _ bus.Event) { d.projectAsks() },
		},
		{
			filter: askStrandingFacts,
			apply: func(d *Daemon, ev bus.Event) {
				if d.mayStrandShownAsks(ev) {
					d.projectAsks()
				}
			},
		},
		{
			filter: bus.Filter{FactVentChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectVents() },
		},
		{
			filter: bus.Filter{FactPhonesChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectPhones() },
		},
		{
			filter: bus.Filter{FactSendersChanged},
			apply:  func(d *Daemon, _ bus.Event) { d.projectSenders() },
		},
	}
}

func (d *Daemon) ensureEventBus() {
	if d.eventBus != nil {
		return
	}
	var backing bus.Store
	if d.store != nil {
		backing = d.newSQLBusStore()
	}
	d.home.attention.lastFactAt, _ = d.store.NewestBusEventAt()
	d.eventBus = bus.New(bus.Options{
		Store:       backing,
		Log:         d.logf,
		Compactable: CompactableFacts,
		Retention:   bus.RetentionFromEnv(d.logf),
		PinAlarmAge: d.busPinAlarmAge(),
		Clock:       d.clock,
	})
	d.busUnsubscribe = d.eventBus.Subscribe(bus.All, d.projectToClients)
	d.subscribeHomeGatewayFacts()
	d.subscribeInboxFacts()
	d.subscribeMonitorPolicyFacts()
	d.subscribeBotTurns()
	d.subscribeRoutineRuns()
	d.subscribeChatConfigFacts()
	d.subscribeAskTerminalSettling()
	d.subscribeAskedSurfaces()
	d.subscribeFileCopies()
	d.subscribeAttentionFacts()
	d.subscribeDocumentFacts()
	d.subscribeSessionPullRequestFacts()
	d.subscribeTileWaitFacts()
	d.home.gardenSeedEventConsumerErr = d.registerGardenSeedEventConsumer()
}

func (d *Daemon) startEventBus() error {
	d.ensureEventBus()
	if d.home.gardenSeedEventConsumerErr != nil {
		return d.home.gardenSeedEventConsumerErr
	}
	if err := d.validatePendingGardenSeedBells(); err != nil {
		return err
	}
	if err := d.eventBus.Start(); err != nil {
		return err
	}
	d.home.gardenSeedEventConsumerStarted = true
	return nil
}

func (d *Daemon) stopEventBus() {
	if d.home.inboxUnsubscribe != nil {
		d.home.inboxUnsubscribe()
		d.home.inboxUnsubscribe = nil
	}
	d.unsubscribeMonitorPolicyFacts()
	d.unsubscribeBotTurns()
	d.unsubscribeRoutineRuns()
	d.unsubscribeChatConfigFacts()
	d.unsubscribeAskTerminalSettling()
	d.unsubscribeAskedSurfaces()
	d.unsubscribeFileCopies()
	d.unsubscribeAttentionFacts()
	d.unsubscribeDocumentFacts()
	d.unsubscribeSessionPullRequestFacts()
	d.unsubscribeTileWaitFacts()
	d.unsubscribeHomeGatewayFacts()
	if d.busUnsubscribe != nil {
		d.busUnsubscribe()
		d.busUnsubscribe = nil
	}
	if d.eventBus != nil {
		d.eventBus.Stop()
	}
	d.home.gardenSeedEventConsumerStarted = false
}

func (d *Daemon) projectToClients(ev bus.Event) {
	if !d.wsHub.hasClients() {
		return
	}
	for _, p := range wireProjections() {
		if p.filter.Matches(ev.Name) {
			p.apply(d, ev)
		}
	}
	for _, snap := range d.profileSnapshots {
		if snap.Fact == ev.Name {
			d.projectProfileSnapshot(snap)
		}
	}
}

func busFact(name, subject string) store.BusEvent {
	return store.BusEvent{Name: name, Subject: subject}
}

func busFactJSON(name, subject string, payload any) store.BusEvent {
	if payload == nil {
		return store.BusEvent{Name: name, Subject: subject}
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return store.BusEvent{Name: name, Subject: subject}
	}
	return store.BusEvent{Name: name, Subject: subject, Payload: string(raw)}
}

func busEventJSON(name, subject string, payload any) bus.Event {
	if payload == nil {
		return bus.Event{Name: name, Subject: subject}
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return bus.Event{Name: name, Subject: subject}
	}
	return bus.Event{Name: name, Subject: subject, Payload: raw}
}

func (d *Daemon) announceCommitted() {
	if d == nil || d.eventBus == nil {
		return
	}
	d.coalesceSnapshots(d.eventBus.Announce)
}

func (d *Daemon) publishFact(name, subject string, payload any) {
	if d == nil {
		return
	}
	ev := bus.Event{Name: name, Subject: subject}
	if payload != nil {
		raw, err := json.Marshal(payload)
		if err != nil {
			d.logf("bus: marshaling payload for %s (%s): %v", name, subject, err)
			return
		}
		ev.Payload = raw
	}
	d.publishFacts([]bus.Event{ev})
}

func (d *Daemon) publishFacts(facts []bus.Event) {
	if d == nil || len(facts) == 0 {
		return
	}
	d.coalesceSnapshots(func() {
		if d.eventBus == nil {
			for _, ev := range facts {
				d.projectToClients(ev)
			}
			return
		}
		if _, err := d.eventBus.PublishBatch(facts); err != nil {
			d.logf("bus: publishing %d facts: %v", len(facts), err)
		}
	})
}

func decodeFact[T any](d *Daemon, ev bus.Event) (T, bool) {
	var out T
	if err := ev.Decode(&out); err != nil {
		d.logf("bus: decoding %s payload for %s: %v", ev.Name, ev.Subject, err)
		return out, false
	}
	return out, true
}

func (d *Daemon) coalesceSnapshots(fn func()) {
	d.snapshotMu.Lock()
	d.snapshotDepth++
	d.snapshotMu.Unlock()

	defer func() {
		d.snapshotMu.Lock()
		d.snapshotDepth--
		d.snapshotMu.Unlock()
		d.sendPendingSnapshots()
	}()

	fn()
}

func (d *Daemon) sendPendingSnapshots() {
	for pushes := d.claimPendingSnapshots(); len(pushes) > 0; pushes = d.claimPendingSnapshots() {
		d.sendSnapshots(pushes)
	}
}

func (d *Daemon) claimPendingSnapshots() []func() {
	d.snapshotMu.Lock()
	defer d.snapshotMu.Unlock()
	if d.sendingSnapshots || d.snapshotDepth > 0 || len(d.pendingSnapshotOrder) == 0 {
		return nil
	}
	pushes := make([]func(), 0, len(d.pendingSnapshotOrder))
	for _, key := range d.pendingSnapshotOrder {
		pushes = append(pushes, d.pendingSnapshots[key])
	}
	d.pendingSnapshots, d.pendingSnapshotOrder = nil, nil
	d.sendingSnapshots = true
	return pushes
}

func (d *Daemon) sendSnapshots(pushes []func()) {
	defer func() {
		d.snapshotMu.Lock()
		d.sendingSnapshots = false
		d.snapshotMu.Unlock()
	}()
	if !d.wsHub.hasClients() {
		return
	}
	for _, push := range pushes {
		push()
	}
}

func (d *Daemon) projectSnapshot(key string, push func()) {
	d.queueSnapshot(key, push, true)
}

func (d *Daemon) projectSnapshotUnlessPending(key string, push func()) {
	d.queueSnapshot(key, push, false)
}

func (d *Daemon) queueSnapshot(key string, push func(), replacePending bool) {
	if !d.wsHub.hasClients() {
		return
	}
	d.snapshotMu.Lock()
	if d.pendingSnapshots == nil {
		d.pendingSnapshots = map[string]func(){}
	}
	_, seen := d.pendingSnapshots[key]
	if !seen {
		d.pendingSnapshotOrder = append(d.pendingSnapshotOrder, key)
	}
	if !seen || replacePending {
		d.pendingSnapshots[key] = push
	}
	d.snapshotMu.Unlock()
	d.sendPendingSnapshots()
}

const (
	snapshotSessions       = "sessions_updated"
	snapshotGarden         = "garden_seeds_updated"
	snapshotGardenBeds     = "garden_beds_updated"
	snapshotAsks           = "asks_updated"
	snapshotVents          = "vents_updated"
	snapshotPhones         = "phones_updated"
	snapshotSenders        = "senders_updated"
	snapshotCrew           = "crew_updated"
	snapshotPRs            = "prs_updated"
	snapshotRepos          = "repos_updated"
	snapshotAuthors        = "authors_updated"
	snapshotGHHosts        = "github_hosts_updated"
	snapshotPlugins        = "plugins_updated"
	snapshotSettings       = "settings_updated"
	snapshotHarnessCatalog = "harness_catalog"
	snapshotNotifs         = "notifications_updated"
	snapshotAutomations    = "automations_changed"
	snapshotTasks          = "tasks_changed"
)

func wireEqual(a, b any) bool {
	rawA, errA := json.Marshal(a)
	rawB, errB := json.Marshal(b)
	if errA != nil || errB != nil {
		return false
	}
	return bytes.Equal(rawA, rawB)
}

func (d *Daemon) projectSessionMessagesChanged(sessionID protocol.SessionID) {
	if d.wsHub == nil {
		return
	}
	d.wsHub.PublishToProfile(d.sessionProfileOwner(sessionID), &protocol.SessionMessagesChangedMessage{
		Event:     protocol.EventSessionMessagesChanged,
		SessionID: sessionID,
	})
}

func (d *Daemon) projectSessionRespawned(ev bus.Event) {
	respawn, _ := decodeFact[ptyRespawn](d, ev)
	terminal := respawn.Terminal
	if terminal == "" {
		terminal = ev.Subject
	}
	sessionID := protocol.SessionID(ev.Subject)
	d.projectSessionMessage(d.sessionProfileOwner(sessionID), sessionID, &protocol.WebSocketEvent{
		Event: protocol.EventRuntimeRespawned,
		ID:    protocol.Ptr(terminal),
	})
}

func (d *Daemon) projectKeptConversationsChanged(ev bus.Event) {
	if d.store == nil || d.wsHub == nil {
		return
	}
	sessions, err := d.store.ConversationSessions(ev.Subject)
	if err != nil {
		return
	}
	seen := map[string]bool{}
	for _, s := range sessions {
		if s.ProfileID == "" || seen[s.ProfileID] {
			continue
		}
		seen[s.ProfileID] = true
		profileID := s.ProfileID
		d.projectSnapshot(protocol.EventKeptConversationsChanged+":"+profileID, func() {
			d.wsHub.PublishToProfile(profileID, &protocol.WebSocketEvent{Event: protocol.EventKeptConversationsChanged})
		})
	}
}

func (d *Daemon) BusStatus() (bus.Status, error) {
	if d.eventBus == nil {
		return bus.Status{}, nil
	}
	return d.eventBus.Status()
}
