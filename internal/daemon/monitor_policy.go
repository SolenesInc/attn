package daemon

import (
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

type monitorPolicySources struct {
	chiefs     map[string]protocol.SessionID
	crewBound  map[protocol.SessionID]bool
	bots       map[protocol.SessionID]bool
	routines   map[protocol.SessionID]bool
	autoSettle sessionmonitor.AutoSettleSettings
	headless   bool
	titles     bool
	quiet      bool
	replays    bool
}

func (d *Daemon) monitorPolicySources() monitorPolicySources {
	sources := monitorPolicySources{
		chiefs:     d.profileChiefs(),
		crewBound:  map[protocol.SessionID]bool{},
		bots:       map[protocol.SessionID]bool{},
		routines:   map[protocol.SessionID]bool{},
		autoSettle: d.autoSettleSettings(),
		headless:   headless.Enabled(),
		titles:     sessionAutoTitleEnabled() && d.sessionTitleExec != nil,
		quiet:      d.quietNotifications(),
		replays:    d.on(setting.StateReplayEnabled),
	}
	if members, _, err := d.readCrewMembers(); err == nil {
		for _, member := range members {
			if d.crewBindingLive(member) {
				sources.crewBound[member.BindingSession] = true
			}
		}
	}
	if bots, err := d.store.AllBots(); err == nil {
		for _, b := range bots {
			sources.bots[protocol.SessionID(b.SessionID)] = true
		}
	}
	if chats, err := d.store.RoutineChats(); err == nil {
		for _, chat := range chats {
			sources.routines[chat.Session] = true
		}
	}
	return sources
}

func (d *Daemon) monitorPolicyFrom(sources monitorPolicySources, sessionID protocol.SessionID) sessionmonitor.Policy {
	policy := sessionmonitor.Policy{AutoSettle: sources.autoSettle, Headless: sources.headless, QuietNotifications: sources.quiet && !sources.bots[sessionID], ReplaysStates: sources.replays, CrewBound: sources.crewBound[sessionID], Bot: sources.bots[sessionID], Routine: sources.routines[sessionID]}
	session := d.store.Get(sessionID)
	if session == nil {
		policy.Signals = d.signalsOf("", harness.Terminal)
		return policy
	}
	policy.Signals = d.signalsOf(session.Agent, session.Kind)
	policy.ChiefOfStaff = session.ProfileID != "" && sources.chiefs[session.ProfileID] == sessionID
	policy.TitlesAllowed = sources.titles && !policy.CrewBound &&
		d.store.SessionLabels(sessionID).UserLabel == "" &&
		store.SessionLabelIsPlaceholder(session.Label, session.Directory, sessionID)
	return policy
}

func monitorPolicySetting(key string) bool {
	switch key {
	case setting.AutoSettleEnabled.Key, setting.AutoSettleArmSeconds.Key, setting.AutoSettleCountdownSeconds.Key, setting.HeadlessTasksEnabled.Key,
		setting.QueueQuietNotifications.Key, setting.QueueModeEnabled.Key, setting.StateReplayEnabled.Key:
		return true
	}
	return false
}

func (d *Daemon) pushMonitorPolicies() {
	r := d.monitors()
	r.policyMu.Lock()
	defer r.policyMu.Unlock()
	monitors := r.each()
	if len(monitors) == 0 {
		return
	}
	sources := d.monitorPolicySources()
	for sessionID, monitor := range monitors {
		monitor.SetPolicy(d.monitorPolicyFrom(sources, sessionID))
	}
}

func (d *Daemon) subscribeMonitorPolicyFacts() {
	d.monitorPolicyUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactSessionRenamed, FactCrewBound, FactCrewReleased, FactCrewUpdated, FactBotChanged}, func(bus.Event) {
		d.life.Go("pushMonitorPolicies", d.pushMonitorPolicies)
	})
}

func (d *Daemon) unsubscribeMonitorPolicyFacts() {
	if d.monitorPolicyUnsubscribe != nil {
		d.monitorPolicyUnsubscribe()
		d.monitorPolicyUnsubscribe = nil
	}
}
