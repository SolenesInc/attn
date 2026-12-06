package daemon

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type PresenceTier int

const (
	PresenceAway PresenceTier = iota
	PresencePresent
	PresenceWatching
)

func (t PresenceTier) String() string {
	switch t {
	case PresenceWatching:
		return "watching"
	case PresencePresent:
		return "present"
	default:
		return "away"
	}
}

type clientPresence struct {
	Visible          bool
	DashboardVisible bool
	LastInputAt      time.Time
	LockedAt         time.Time
}

func (p clientPresence) presentUntil(idleLimit time.Duration) time.Time {
	if p.LastInputAt.IsZero() {
		return time.Time{}
	}
	until := p.LastInputAt.Add(idleLimit)
	if !p.LockedAt.IsZero() && p.LockedAt.Before(until) {
		return p.LockedAt
	}
	return until
}

func (p clientPresence) showsHome() bool {
	return p.Visible && p.DashboardVisible && p.LockedAt.IsZero()
}

func reportedInputAt(msg *protocol.SetClientPresenceMessage, now time.Time) time.Time {
	return latest(inputAt(msg.IdleSeconds, now), inputAt(msg.SystemIdleSeconds, now))
}

func inputAt(idleSeconds *float64, now time.Time) time.Time {
	if idleSeconds == nil {
		return time.Time{}
	}
	return now.Add(-time.Duration(max(*idleSeconds, 0) * float64(time.Second)))
}

func (c *wsClient) setPresence(msg *protocol.SetClientPresenceMessage, now time.Time) {
	c.presenceMu.Lock()
	defer c.presenceMu.Unlock()
	var lockedAt time.Time
	if protocol.Deref(msg.ScreenLocked) {
		lockedAt = c.presence.LockedAt
		if lockedAt.IsZero() {
			lockedAt = now
		}
	}
	c.presence = clientPresence{
		Visible:          msg.Visible,
		DashboardVisible: msg.DashboardVisible,
		LastInputAt:      latest(c.presence.LastInputAt, reportedInputAt(msg, now)),
		LockedAt:         lockedAt,
	}
}

func (c *wsClient) presenceReport() clientPresence {
	c.presenceMu.RLock()
	defer c.presenceMu.RUnlock()
	return c.presence
}

func (d *Daemon) handleSetClientPresence(client *wsClient, msg *protocol.SetClientPresenceMessage) (stages commandStages) {
	stages.finish("dispatch")
	now := d.clock.Now()
	client.setPresence(msg, now)
	stages.finish("record_presence")
	until := d.presentUntil(&stages)
	stages.finish("read_presence")
	if now.Before(until) {
		d.modelCallSpare.used(d)
		stages.finish("model_call_spare")
	}
	d.phoneHoldChanged()
	stages.finish("notify_phone_hold")
	return stages
}

func (d *Daemon) presenceDeparted(client *wsClient) {
	until := client.presenceReport().presentUntil(d.presenceIdleLimit())
	d.presenceMu.Lock()
	d.departedPresentUntil = latest(d.departedPresentUntil, until)
	d.presenceMu.Unlock()
}

func (d *Daemon) presentUntil(stages *commandStages) time.Time {
	var until time.Time
	if d.wsHub != nil {
		idleLimit := d.presenceIdleLimit()
		stages.finish("read_idle_limit")
		d.wsHub.ForEachClient(func(client *wsClient) {
			until = latest(until, client.presenceReport().presentUntil(idleLimit))
		})
	}
	d.presenceMu.RLock()
	defer d.presenceMu.RUnlock()
	return latest(until, d.departedPresentUntil)
}

func (d *Daemon) PresenceTier() PresenceTier {
	return d.presenceTier(d.clock.Now())
}

func (d *Daemon) presenceTier(now time.Time) PresenceTier {
	if !now.Before(d.presentUntil(nil)) {
		return PresenceAway
	}
	if d.wsHub != nil && d.wsHub.AnyClientMatches(func(client *wsClient) bool { return client.presenceReport().showsHome() }) {
		return PresenceWatching
	}
	return PresencePresent
}

func (d *Daemon) UserAwayFor(now time.Time) time.Duration {
	since := latest(d.startedAt, d.presentUntil(nil))
	if !now.After(since) {
		return 0
	}
	return now.Sub(since)
}
