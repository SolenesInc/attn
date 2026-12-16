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
	reason := pullRequestWakeRisk(seed.ID, wait, toSeed)
	if reason == "" {
		reason = d.tenderWakeRisk(seed, func(id protocol.SessionID) bool { return d.tenderAwake(p, id) }, presumeTenderComesBack)
	}
	if reason == "" {
		return &protocol.WakeCheck{State: protocol.WakeCheckStateOk}
	}
	return &protocol.WakeCheck{State: protocol.WakeCheckStateAtRisk, Reason: protocol.Ptr(reason)}
}

func pullRequestWakeRisk(seedID string, wait garden.Wait, toSeed []store.WatchedPullRequest) string {
	for _, prID := range wait.PullRequestsAwaited() {
		if slices.ContainsFunc(toSeed, func(w store.WatchedPullRequest) bool { return w.Watch.PRID == prID }) {
			continue
		}
		return fmt.Sprintf("no watch on %s sends its updates to %s, so they cannot end the wait; watch it for the seed: {attn pr watch %s --seed %s}",
			prID, seedID, pullRequestURLOf(prID), seedID)
	}
	return ""
}

func pullRequestURLOf(prID string) string {
	host, repo, number, err := protocol.ParsePRID(prID)
	if err != nil {
		return prID
	}
	return fmt.Sprintf("https://%s/%s/pull/%d", host, repo, number)
}

type wakeScrutiny int

const (
	presumeTenderComesBack wakeScrutiny = iota
	verifyTenderComesBack
)

func (d *Daemon) tenderWakeRisk(seed garden.Seed, open func(protocol.SessionID) bool, scrutiny wakeScrutiny) string {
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
	if open(sessionID) {
		return ""
	}
	if !d.tenderResumeOn(seed.ProfileID) {
		return "garden.tender_resume=off resumes no closed tender"
	}
	continuation := d.wakeContinuation(seed, scrutiny)
	if reason := d.continuationMismatch(seed, continuation, true); reason != "" {
		return reason
	}
	if continuation.ResumeCheckFailed {
		return ""
	}
	_, reason := d.reopenBlock(seed, continuation)
	return reason
}

func (d *Daemon) tenderAwake(p parties, id protocol.SessionID) bool {
	return p.sessions[id].open || d.sessionHasLiveWorker(id)
}

func presumeResumable(harness.ConversationRef) harness.Availability {
	return harness.Availability{Resumable: true}
}

func (d *Daemon) refuseWaitThatCannotWake(seed garden.Seed, closing protocol.SessionID) error {
	p := d.partiesNow()
	open := func(id protocol.SessionID) bool { return id != closing && d.tenderAwake(p, id) }
	reason := d.tenderWakeRisk(seed, open, verifyTenderComesBack)
	if reason == "" {
		return nil
	}
	return protocol.Refuse(protocol.RefusalWrongState,
		"attn could not wake the tender of %s when this wait ends: %s. Fix that first, or hand the seed to an agent that can wake: {attn delegate --seed %s --handover -m \"<what comes next>\"}",
		seed.ID, reason, seed.ID)
}

func (d *Daemon) watchPullRequestForSeed(rec store.SessionPullRequestRecord, seedID string) error {
	seedMail := who.ToTenderOf(seedID)
	held, holds := d.heldPullRequestWatch(rec)
	if !holds {
		if _, watched := d.store.PullRequestWatch(seedMail, rec.PRID); watched {
			return nil
		}
		return d.watchSessionPullRequest(rec, seedID, prreadiness.ModeGreen, "")
	}
	moved, err := d.store.MovePullRequestWatch(held.To, seedMail, rec.PRID)
	if err != nil || !moved {
		return err
	}
	d.kickInboxAfterCommit(held.To, seedMail)
	d.publishSessionPullRequestMembershipChanged(rec.PRID, string(rec.SessionID))
	d.publishWaitViewChanged(seedMail)
	return nil
}

func (d *Daemon) heldPullRequestWatch(rec store.SessionPullRequestRecord) (store.PullRequestWatch, bool) {
	for _, address := range d.inboxRoleAddresses(rec.SessionID) {
		if watch, exists := d.store.PullRequestWatch(address, rec.PRID); exists {
			return watch, true
		}
	}
	return store.PullRequestWatch{}, false
}
