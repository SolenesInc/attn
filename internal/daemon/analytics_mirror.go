package daemon

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	analyticsMirrorConsumer = "analytics-mirror"
	ventFactPrefix          = "vent."
	sessionFactPrefix       = "session."
	worktreeFactPrefix      = "worktree."
)

func (d *Daemon) startAnalyticsMirror(secret []byte) error {
	if d.eventBus.Registered(analyticsMirrorConsumer) {
		return nil
	}
	return d.eventBus.Register(analyticsMirrorConsumer, bus.All, func(_ context.Context, ev bus.Event) error {
		if strings.HasPrefix(ev.Name, ventFactPrefix) || ev.Name == FactSessionCostChanged {
			return nil
		}
		return d.store.AppendAnalyticsRecord(analytics.Record{
			Stream:  analytics.StreamBus,
			Seq:     ev.Seq,
			Name:    ev.Name,
			Subject: mirroredSubject(secret, ev),
			At:      ev.CreatedAt,
			Bytes:   len(ev.Payload),
			Props:   analytics.Props(ev.Payload, analytics.BusFields[ev.Name], secret, d.derivedFactTraits(ev)),
		}, d.analyticsBuild(), secret, d.analyticsCopySource())
	})
}

func mirroredSubject(secret []byte, ev bus.Event) string {
	if ev.Name == FactSettingChanged {
		if spec, ok := lookupSetting(ev.Subject); ok {
			return spec.Key
		}
	}
	return analytics.HashSubject(secret, ev.Subject)
}

func (d *Daemon) stopAnalyticsMirror() error {
	return d.eventBus.Unregister(analyticsMirrorConsumer)
}

func (d *Daemon) derivedFactTraits(ev bus.Event) analytics.Derived {
	switch {
	case strings.HasPrefix(ev.Name, sessionFactPrefix):
		session := d.store.Get(protocol.SessionID(ev.Subject))
		if session == nil {
			return analytics.Derived{}
		}
		traits := d.sessionTraitsOf(session)
		if view, ok := d.sessionEventView(session.ID, ev); ok && view.State.V.State != "" {
			traits.State = string(view.State.V.State)
		}
		return analytics.Derived{Session: traits, Repo: repoTraits(d.localDirectory(session))}
	case strings.HasPrefix(ev.Name, worktreeFactPrefix) && ev.Name != FactWorktreeSessionsRemoved:
		return analytics.Derived{Repo: repoTraits(ev.Subject)}
	default:
		return analytics.Derived{}
	}
}

func (d *Daemon) sessionTraits(id protocol.SessionID) *analytics.SessionTraits {
	session := d.store.Get(id)
	if session == nil {
		return nil
	}
	return d.sessionTraitsOf(session)
}

func (d *Daemon) sessionTraitsOf(session *protocol.Session) *analytics.SessionTraits {
	intent, _ := d.store.LaunchIntent(session.ID)
	models := d.sessionModels(session, intent)
	return &analytics.SessionTraits{
		Harness:        session.Agent,
		Model:          models.reported,
		ModelRequested: models.requested,
		Launch:         d.sessionLaunch(session.ID, intent),
		State:          string(session.State),
	}
}

func (d *Daemon) sessionLaunch(id protocol.SessionID, intent store.LaunchIntent) analytics.Launch {
	member, crewBound := d.crewMemberBoundToSession(id)
	automated, _ := d.automationProvenanceForSession(id)
	switch {
	case member.Chief:
		return analytics.LaunchChief
	case crewBound:
		return analytics.LaunchCrew
	case automated != nil:
		return analytics.LaunchAutomation
	case d.store.SessionDelegated(id):
		return analytics.LaunchDelegation
	}
	return analytics.LaunchUser
}

func repoTraits(dir string) *analytics.RepoTraits {
	if dir == "" {
		return nil
	}
	traits, ok := git.ReadRepoTraits(dir)
	if !ok {
		return nil
	}
	return &analytics.RepoTraits{AgentsMD: traits.HasAgentsMD, ClaudeMD: traits.HasClaudeMD, Worktree: traits.IsWorktree, Remote: traits.HasRemote}
}
