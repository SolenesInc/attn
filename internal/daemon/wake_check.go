package daemon

import (
	"fmt"
	"slices"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/prreadiness"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) wakeCheck(seed garden.Seed, p parties, wait garden.Wait, toSeed []store.WatchedPullRequest) *protocol.WakeCheck {
	reason := d.pullRequestWakeRisk(seed.ID, wait, toSeed)
	if reason == "" {
		reason = d.tenderWakeRisk(seed, p)
	}
	if reason == "" {
		return &protocol.WakeCheck{State: protocol.WakeCheckStateOk}
	}
	return &protocol.WakeCheck{State: protocol.WakeCheckStateAtRisk, Reason: protocol.Ptr(reason)}
}

func (d *Daemon) pullRequestWakeRisk(seedID string, wait garden.Wait, toSeed []store.WatchedPullRequest) string {
	for _, prID := range wait.PullRequestsAwaited() {
		if slices.ContainsFunc(toSeed, func(w store.WatchedPullRequest) bool { return w.Watch.PRID == prID }) {
			continue
		}
		for _, watch := range d.store.PullRequestWatches() {
			if watch.PRID != prID {
				continue
			}
			return fmt.Sprintf("the watch on %s sends its updates to %s, not to %s, so they do not end the wait; address it to the seed: {attn pr watch %s --seed %s}",
				prID, watch.To, seedID, d.watchedPullRequestURL(watch), seedID)
		}
	}
	return ""
}

func (d *Daemon) watchedPullRequestURL(watch store.PullRequestWatch) string {
	watched, _ := d.store.PullRequestWatchesTo(watch.To)
	for _, w := range watched {
		if w.Watch.PRID == watch.PRID {
			return w.Record.URL
		}
	}
	return "<url>"
}

func (d *Daemon) tenderWakeRisk(seed garden.Seed, p parties) string {
	if key, member := seed.Tender.Member(); member {
		if retired, ok := d.retiredCrewMember(key.String()); ok {
			return retiredMemberError(retired).Error()
		}
		return ""
	}
	sessionID, isSession := seed.Tender.Session()
	if !isSession {
		return ""
	}
	if host := d.unreachableSessionHost(sessionID); host != "" {
		return d.outpostUnreachableReason(host)
	}
	if p.sessions[sessionID].open {
		return ""
	}
	continuation := d.continuationChecked(seed, presumeResumable)
	switch {
	case continuation == nil:
		return fmt.Sprintf("%s was tended by %s, but no continuation was saved", seed.ID, d.partyName(seed.Tender))
	case protocol.TrimID(continuation.Execution.SessionID) != sessionID:
		return fmt.Sprintf("%s names session %s as its tender, but its saved conversation is session %s's", seed.ID, shortSessionID(sessionID), shortSessionID(continuation.Execution.SessionID))
	case !continuation.ResumeAvailable:
		return continuation.ResumeReason
	}
	return ""
}

func presumeResumable(harness.ConversationRef) harness.Availability {
	return harness.Availability{Resumable: true}
}

func (d *Daemon) refuseWaitThatCannotWake(seed garden.Seed) error {
	reason := d.tenderWakeRisk(seed, d.partiesNow())
	if reason == "" {
		return nil
	}
	return protocol.Refuse(protocol.RefusalWrongState,
		"attn could not wake the tender of %s when this wait ends: %s. Fix that first, or hand the seed to an agent that can wake: {attn delegate --seed %s --handover -m \"<what comes next>\"}",
		seed.ID, reason, seed.ID)
}

func (d *Daemon) watchPullRequestForSeed(rec store.SessionPullRequestRecord, seedID string) error {
	held, holds := d.heldPullRequestWatch(rec)
	if _, watched := d.store.PullRequestWatch(who.ToTenderOf(seedID), rec.PRID); !watched {
		mode, reviewer := prreadiness.ModeGreen, ""
		if holds {
			mode, reviewer = held.Mode, held.Reviewer
		}
		if err := d.watchSessionPullRequest(rec, seedID, mode, reviewer); err != nil {
			return err
		}
	}
	if !holds {
		return nil
	}
	_, err := d.stopPullRequestWatch(held.To, rec.PRID)
	return err
}

func (d *Daemon) heldPullRequestWatch(rec store.SessionPullRequestRecord) (store.PullRequestWatch, bool) {
	for _, address := range d.inboxRoleAddresses(rec.SessionID) {
		if watch, exists := d.store.PullRequestWatch(address, rec.PRID); exists {
			return watch, true
		}
	}
	return store.PullRequestWatch{}, false
}
