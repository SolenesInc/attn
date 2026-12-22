package daemon

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	tenderResumeLimit             = 48
	tenderResumeWindow            = 24 * time.Hour
	notificationKindResumeBlocked = "tender_resume_blocked"
	notificationActionOpenSeed    = "open_seed"
)

var errTenderOutpostLost = errors.New("the tender's outpost did not answer the resume's checks")

func (d *Daemon) tenderResumeOn(profileID string) bool {
	return strings.ToLower(strings.TrimSpace(d.store.ProfileSetting(profileID, setting.GardenTenderResume.Key))) != "off"
}

type tenderResumeLedger struct {
	mu         sync.Mutex
	stamps     map[string][]time.Time
	blocked    map[string]string
	unreturned map[string]string
}

func (l *tenderResumeLedger) reopensAt(seedID string, now time.Time) (time.Time, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	kept := l.pruneLocked(seedID, now)
	if len(kept) < tenderResumeLimit {
		return time.Time{}, false
	}
	return kept[0].Add(tenderResumeWindow), true
}

func (l *tenderResumeLedger) charge(seedID string, now time.Time) int {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.stamps == nil {
		l.stamps = make(map[string][]time.Time)
	}
	for id := range l.stamps {
		l.pruneLocked(id, now)
	}
	l.stamps[seedID] = append(l.stamps[seedID], now)
	return len(l.stamps[seedID])
}

func (l *tenderResumeLedger) pruneLocked(seedID string, now time.Time) []time.Time {
	cutoff := now.Add(-tenderResumeWindow)
	kept := slices.DeleteFunc(l.stamps[seedID], func(at time.Time) bool { return !at.After(cutoff) })
	if len(kept) == 0 {
		delete(l.stamps, seedID)
		return nil
	}
	l.stamps[seedID] = kept
	return kept
}

func (l *tenderResumeLedger) forget(seedID string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	delete(l.stamps, seedID)
	delete(l.blocked, seedID)
	delete(l.unreturned, seedID)
}

func (l *tenderResumeLedger) noteUnreturned(seedID, reason string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.unreturned[seedID] == reason {
		return false
	}
	if l.unreturned == nil {
		l.unreturned = make(map[string]string)
	}
	l.unreturned[seedID] = reason
	return true
}

func (l *tenderResumeLedger) returned(seedID string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	delete(l.unreturned, seedID)
}

func (l *tenderResumeLedger) block(seedID, reason string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.blocked[seedID] == reason {
		return false
	}
	if l.blocked == nil {
		l.blocked = make(map[string]string)
	}
	l.blocked[seedID] = reason
	return true
}

func (l *tenderResumeLedger) unblock(seedID string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	_, blocked := l.blocked[seedID]
	delete(l.blocked, seedID)
	return blocked
}

func (l *tenderResumeLedger) blockedReason(seedID string) string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.blocked[seedID]
}

type tenderResumeDelivery struct {
	session protocol.SessionID
	seedID  string
	title   string
	note    string
	channel bool
}

func newTenderResume(session protocol.SessionID, seed garden.Seed, wait *store.SeedWait, channel bool) *tenderResumeDelivery {
	return &tenderResumeDelivery{session: session, seedID: seed.ID, title: seed.Title, note: wait.Note, channel: channel}
}

func (d *Daemon) memberTenderResume(seedID string, session protocol.SessionID) (*tenderResumeDelivery, error) {
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return nil, err
	}
	wait, err := d.seedWait(seed)
	if err != nil || wait == nil {
		return nil, err
	}
	channel := false
	if holder := d.store.Get(session); holder != nil {
		channel = d.hasChannel(d.adapterOf(holder.Agent, holder.Kind))
	} else if entry := d.store.SessionLedgerEntry(session); entry != nil {
		channel = d.hasChannel(d.adapterOf(entry.Agent, entry.Kind))
	}
	return newTenderResume(session, seed, wait, channel), nil
}

type tenderResumeTripwire struct{ reopensAt time.Time }

func (e tenderResumeTripwire) Error() string {
	return fmt.Sprintf("tender_resume_tripwire=%d per %s; attn resumed the seed's tender %d times in the last %s, which no healthy seed does, so attn stopped resuming it until %s",
		tenderResumeLimit, tenderResumeWindow, tenderResumeLimit, tenderResumeWindow, e.reopensAt.UTC().Format(time.RFC3339))
}

func (d *Daemon) firstUnreadWake(a who.Address, seed garden.Seed, wait store.SeedWait) (*store.InboxDelivery, error) {
	deliveries, err := d.store.UnreadInboxDeliveries(a)
	if err != nil {
		return nil, err
	}
	for i, delivery := range deliveries {
		if delivery.Item.Attempts >= inbox.MaxAttempts {
			continue
		}
		_, wakes, err := d.waitEndOf(seed, wait, delivery.Item.Item)
		if err != nil {
			return nil, err
		}
		if wakes {
			return &deliveries[i], nil
		}
	}
	return nil, nil
}

type seedMailWaking struct {
	seed garden.Seed
	wait *store.SeedWait
	by   *store.InboxDelivery
}

func (d *Daemon) seedMailWake(a who.Address, seedID string) (waking seedMailWaking, held string, err error) {
	waking.seed, _, err = d.readSeed(seedID)
	if err != nil {
		return waking, "", err
	}
	waking.wait, err = d.seedWait(waking.seed)
	if err != nil || waking.wait == nil {
		return waking, "", err
	}
	waking.by, err = d.firstUnreadWake(a, waking.seed, *waking.wait)
	if err != nil {
		return waking, "", err
	}
	if waking.by == nil {
		return waking, fmt.Sprintf("queued: nothing in %s's mailbox ends its wait, so the mail waits there until its tender wakes", seedID), nil
	}
	return waking, "", nil
}

func (d *Daemon) awaitTenderHarness(ctx context.Context, seedID string) {
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return
	}
	sessionID, session := seed.Tender.Session()
	if !session || d.sessionHost(sessionID) != "" {
		return
	}
	if entry := d.store.SessionLedgerEntry(sessionID); entry != nil {
		d.awaitHarnessUnder(ctx, entry.Agent)
	}
}

func (d *Daemon) resumeWaitingTenderLocked(a who.Address, waking seedMailWaking, wake *mailboxWake, now time.Time) (inbox.Receipt, error) {
	receipt := inbox.Receipt{Detail: "queued (seed has no reachable tender; waits for its next tender)"}
	seed, wait, resuming := waking.seed, waking.wait, waking.by
	sessionID, session := seed.Tender.Session()
	if !session || wait == nil {
		return receipt, nil
	}
	if !d.tenderResumeOn(seed.ProfileID) {
		receipt.Detail = fmt.Sprintf("queued: %s waits, and garden.tender_resume=off resumes no closed tender", seed.ID)
		return receipt, nil
	}
	waitForOutpost := func() (inbox.Receipt, error) {
		receipt.Detail = fmt.Sprintf("queued: %s waits, and its tender's outpost %s is unreachable; attn tries again when it is back, or in %s", seed.ID, d.outpostName(d.sessionHost(sessionID)), inbox.AttemptDelay)
		d.armMailboxWakeLocked(a, wake, inbox.AttemptDelay)
		return receipt, nil
	}
	if d.unreachableSessionHost(sessionID) != "" {
		return waitForOutpost()
	}
	channel := false
	if entry := d.store.SessionLedgerEntry(sessionID); entry != nil {
		channel = d.hasChannel(d.adapterOf(entry.Agent, entry.Kind))
	}
	if reopensAt, tripped := d.home.tenderResumes.reopensAt(seed.ID, d.clock.Now()); tripped {
		receipt.Detail = d.pauseTenderResume(a, seed, tenderResumeTripwire{reopensAt: reopensAt})
		d.armMailboxWakeLocked(a, wake, reopensAt.Sub(d.clock.Now()))
		return receipt, nil
	}
	bell := d.lockDoorbell(context.Background(), sessionID)
	defer d.releaseDoorbell(sessionID, bell)
	bell.opening = &inboxOpening{address: a, tenderResume: newTenderResume(sessionID, seed, wait, channel)}
	var outcome *seedResumeOutcome
	var count int
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		continuation := d.continuationOnItsMachine(seed)
		if continuation != nil && continuation.OutpostLost {
			d.logf("tender resume: seed %s waits for its tender's outpost: %s", seed.ID, continuation.ResumeReason)
			return errTenderOutpostLost
		}
		admitted, admitErr := d.admitContinuation(protection.Context(), seed, continuation, true)
		if admitErr != nil {
			return admitErr
		}
		started, stampErr := d.store.StampInboxWake(a, sessionID, now)
		if stampErr != nil {
			return stampErr
		}
		if !started {
			return errInboxNoUnread
		}
		d.logInboxExhaustion(a)
		count = d.home.tenderResumes.charge(seed.ID, d.clock.Now())
		var resumeErr error
		outcome, resumeErr = d.resumeAdmittedContinuation(protection, seed, admitted, tenderResumeCause{
			mail: true,
			by:   who.Attn(),
			tend: func(who.Party, who.Actor) error { return nil },
		})
		return resumeErr
	})
	if err != nil || outcome.AlreadyRunning {
		bell.opening = nil
	}
	if errors.Is(err, errTenderOutpostLost) {
		return waitForOutpost()
	}
	if errors.Is(err, errInboxNoUnread) {
		return receipt, nil
	}
	if blocked := (tenderResumeBlocked{}); errors.As(err, &blocked) {
		receipt.Detail = d.blockTenderResume(a, seed, blocked.Error())
		return receipt, nil
	}
	if unchecked := (continuationDirectoryUnchecked{}); errors.As(err, &unchecked) {
		d.logf("tender resume: seed %s: %v", seed.ID, err)
		receipt.Detail = d.chargeFailedResumeLocked(a, wake, seed, sessionID, unchecked, now)
		return receipt, nil
	}
	if returning := (continuationReturning{}); errors.As(err, &returning) {
		d.returnTenderWorktree(a, seed, returning.back)
		receipt.Detail = fmt.Sprintf("queued: %s waits while %s; the mail is delivered once its tender is back", seed.ID, returning.Error())
		d.armMailboxWakeLocked(a, wake, inbox.AttemptDelay)
		return receipt, nil
	}
	if notAdmitted := (continuationNotAdmitted{}); errors.As(err, &notAdmitted) {
		d.logf("tender resume: seed %s: the directory of session %s was not admitted, retrying in %s: %v", seed.ID, sessionID, inbox.AttemptDelay, err)
		receipt.Detail = err.Error()
		d.armMailboxWakeLocked(a, wake, inbox.AttemptDelay)
		return receipt, nil
	}
	if err != nil {
		d.logf("tender resume: seed %s: reopening session %s failed, retrying in %s: %v", seed.ID, sessionID, inbox.AttemptDelay, err)
		d.closeTenderAfterFailedResume(sessionID, err)
		if remaining, attemptErr := d.store.InboxAttempt(a); attemptErr == nil && remaining.Live == 0 {
			receipt.Detail = d.blockTenderResume(a, seed, err.Error())
			return receipt, nil
		}
		receipt.Detail = d.retryRefusedStartLocked(a, wake, err.Error())
		return receipt, nil
	}
	d.unblockTenderResume(seed.ID)
	d.logf("tender resume: seed %s reopened session %s for %s (resume %d of %d in %s)", seed.ID, outcome.SessionID, describeInboxItem(resuming.Item), count, tenderResumeLimit, tenderResumeWindow)
	if outcome.AlreadyRunning {
		d.kickInbox(a)
		receipt.Detail = "notified the running tender of " + seed.ID
		return receipt, nil
	}
	d.kickInbox(a)
	receipt.Detail = fmt.Sprintf("reopened session %s, the waiting tender of %s; the mail is delivered once it reads input", shortSessionID(outcome.SessionID), seed.ID)
	return receipt, nil
}

func (d *Daemon) returnTenderWorktree(a who.Address, seed garden.Seed, back worktreeReturn) {
	d.life.Go("tenderWorktreeReturn", func() {
		defer pausepoint.At(pausepoint.TenderWorktreeReturnEnded)
		_, err := d.returnToWorktree(d.life.Context(), back)
		if refused := (worktreeReturnRefused{}); errors.As(err, &refused) {
			d.logf("tender resume: seed %s: the worktree of session %s cannot come back: %v", seed.ID, back.target.SessionID, err)
			d.chargeFailedWorktreeReturn(a, seed, back.target.SessionID, err)
			return
		}
		if err != nil {
			d.logf("tender resume: seed %s: the worktree of session %s did not come back, retrying in %s: %v", seed.ID, back.target.SessionID, inbox.AttemptDelay, err)
			d.noteUnreturnedWorktree(a, seed, err)
			return
		}
		d.home.tenderResumes.returned(seed.ID)
		d.kickInbox(a)
	})
}

func (d *Daemon) chargeFailedWorktreeReturn(a who.Address, seed garden.Seed, sessionID protocol.SessionID, failure error) {
	wake := d.lockMailboxWake(context.Background(), a)
	defer wake.gate.unlock()
	if wake.stopped || d.life.Ended() {
		return
	}
	now := d.clock.Now()
	attempt, err := d.store.InboxAttempt(a)
	if err != nil {
		d.logf("tender resume: seed %s: %v", seed.ID, err)
		return
	}
	alreadyChargedByAnotherWaiter := inbox.Due(attempt.Last, now).After(now)
	if alreadyChargedByAnotherWaiter {
		return
	}
	d.chargeFailedResumeLocked(a, wake, seed, sessionID, failure, now)
}

func (d *Daemon) chargeFailedResumeLocked(a who.Address, wake *mailboxWake, seed garden.Seed, sessionID protocol.SessionID, failure error, now time.Time) string {
	if started, err := d.store.StampInboxWake(a, sessionID, now); err != nil || !started {
		if err != nil {
			d.logf("tender resume: seed %s: %v", seed.ID, err)
		}
		return failure.Error()
	}
	if remaining, err := d.store.InboxAttempt(a); err == nil && remaining.Live == 0 {
		return d.blockTenderResume(a, seed, failure.Error())
	}
	return d.retryRefusedStartLocked(a, wake, failure.Error())
}

func (d *Daemon) noteUnreturnedWorktree(a who.Address, seed garden.Seed, failure error) {
	if !d.home.tenderResumes.noteUnreturned(seed.ID, failure.Error()) {
		return
	}
	body := fmt.Sprintf("attn could not put back this seed's tender's worktree for %s: %s. The mail waits in the seed's mailbox, and attn tries again every %s.", d.seedMailCause(a), failure, inbox.AttemptDelay)
	sessionTender, _ := seed.Tender.Session()
	if _, err := d.appendSeedNote(seed.ID, body, who.Attn(), garden.NoteKindNote, nil, false, sessionTender); err != nil {
		d.logf("tender resume: note the failed worktree return on %s: %v", seed.ID, err)
	}
}

func (d *Daemon) kickWaitingTendersOn(host string) {
	addresses, err := d.store.UnreadInboxAddresses()
	if err != nil {
		d.logf("inbox: outpost %s back: %v", host, err)
		return
	}
	for _, address := range addresses {
		seedID, seedMail := address.TenderOf()
		if !seedMail {
			continue
		}
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			d.logf("inbox: outpost %s back: %v", host, err)
			continue
		}
		wait, err := d.seedWait(seed)
		if err != nil {
			d.logf("inbox: outpost %s back: %v", host, err)
			continue
		}
		if d.tenderResumeBlockedBy(seedID, wait) != "" {
			continue
		}
		if tender, session := seed.Tender.Session(); session && d.sessionHost(tender) == host {
			d.kickInbox(address)
		}
	}
}

func (d *Daemon) closeTenderAfterFailedResume(sessionID protocol.SessionID, failure error) {
	if d.store.Get(sessionID) == nil || d.sessionHasLiveWorker(sessionID) {
		return
	}
	closing, err := d.beginSessionClose(sessionID, store.SessionClose{By: who.Attn(), Reason: "attn could not resume it for seed mail: " + failure.Error()}, nil)
	if err != nil {
		d.logf("tender resume: closing session %s after its failed resume: %v", sessionID, err)
		return
	}
	d.finishSessionClose(sessionID, closing)
}

func (d *Daemon) seedMailCause(a who.Address) string {
	deliveries, err := d.store.UnreadInboxDeliveries(a)
	if err != nil || len(deliveries) == 0 {
		return "seed mail"
	}
	return describeInboxItem(deliveries[0].Item)
}

func describeInboxItem(item store.InboxItem) string {
	what := strings.TrimSpace(item.Hint)
	switch {
	case item.Kind == inbox.Notice && item.Source == seedWaitDeadlineSource:
		what = "its wait's deadline"
	case item.Kind == inbox.Notice && item.Source == seedWaitWakeNowSource:
		what = "Wake now"
	case item.Kind == inbox.PeerMessage:
		what = "a message"
	case item.Kind == inbox.SeedUpdate:
		what = item.Source + " " + what
	case what == "":
		what = string(item.Kind)
	}
	return fmt.Sprintf("%s (inbox item %s)", what, item.ID)
}

func (d *Daemon) blockTenderResume(a who.Address, seed garden.Seed, reason string) string {
	first, err := d.store.BlockSeedWaitResume(seed.ID, reason)
	if err != nil {
		d.logf("tender resume: recording the block on %s failed, so it lasts until the daemon stops: %v", seed.ID, err)
		first = d.home.tenderResumes.block(seed.ID, reason)
	}
	return d.announceTenderResumeBlock(a, seed, reason, first)
}

func (d *Daemon) pauseTenderResume(a who.Address, seed garden.Seed, tripwire tenderResumeTripwire) string {
	reason := tripwire.Error()
	return d.announceTenderResumeBlock(a, seed, reason, d.home.tenderResumes.block(seed.ID, reason))
}

func (d *Daemon) tenderResumeBlockedBy(seedID string, wait *store.SeedWait) string {
	if reason := d.home.tenderResumes.blockedReason(seedID); reason != "" {
		return reason
	}
	if wait.Open() {
		return wait.ResumeBlocked
	}
	return ""
}

func (d *Daemon) announceTenderResumeBlock(a who.Address, seed garden.Seed, reason string, first bool) string {
	detail := fmt.Sprintf("queued: %s waits, but attn cannot resume its tender: %s", seed.ID, reason)
	if !first {
		return detail
	}
	d.publishWaitViewChanged(who.ToTenderOf(seed.ID))
	item := d.seedMailCause(a)
	d.logf("tender resume: seed %s blocked for %s: %s", seed.ID, item, reason)
	body := fmt.Sprintf("attn could not resume this seed's tender for %s: %s. The mail waits in the seed's mailbox, the wait stays open, and attn does not retry this resume by itself.", item, reason)
	_, memberTender := seed.Tender.Member()
	sessionTender, _ := seed.Tender.Session()
	if _, err := d.appendSeedNote(seed.ID, body, who.Attn(), garden.NoteKindNote, nil, !memberTender, sessionTender); err != nil {
		d.logf("tender resume: note the block on %s: %v", seed.ID, err)
	}
	_, err := d.store.AddNotification(store.NotificationRecord{
		Kind:       notificationKindResumeBlocked,
		Severity:   store.NotificationCritical,
		Title:      fmt.Sprintf("%s could not resume its tender", seed.ID),
		Body:       fmt.Sprintf("%s %q waits and got %s, but attn could not resume its tender: %s", seed.ID, seed.Title, item, reason),
		Impact:     "The mail waits in the seed's mailbox until someone tends the seed.",
		Actions:    []store.NotificationAction{{Kind: notificationActionOpenSeed, Label: "Open seed", TargetID: protocol.SessionID(seed.ID)}},
		SourceKind: "seed",
		SourceID:   seed.ID,
		ProfileID:  seed.ProfileID,
	}, d.clock.Wall(), FactNotificationCreated)
	if err != nil {
		d.logf("tender resume: notify about %s: %v", seed.ID, err)
		return detail
	}
	d.announceCommitted()
	return detail
}

func (d *Daemon) unblockTenderResume(seedID string) {
	inMemory := d.home.tenderResumes.unblock(seedID)
	recorded, err := d.store.UnblockSeedWaitResume(seedID)
	if err != nil {
		d.logf("tender resume: clearing the recorded block on %s failed: %v", seedID, err)
	}
	if inMemory || recorded {
		d.publishWaitViewChanged(who.ToTenderOf(seedID))
	}
}

func (d *Daemon) tenderResumeText(delivery *tenderResumeDelivery) string {
	return prompts.RenderText("session", "tender-resume", prompts.Values{
		"seed_id":     delivery.seedID,
		"seed_title":  delivery.title,
		"note":        delivery.note,
		"agent_tools": strconv.FormatBool(d.sessionCarriesAgentTools(delivery.session)),
	})
}

func (d *Daemon) tenderResumeModMissed(ctx context.Context, session protocol.SessionID, reason string) {
	bell := d.lockDoorbell(ctx, session)
	defer d.releaseDoorbell(session, bell)
	opening := bell.opening
	if opening == nil || opening.tenderResume == nil || !opening.tenderResume.channel {
		return
	}
	seed, _, err := d.readSeed(opening.tenderResume.seedID)
	if err != nil {
		d.logf("tender resume: %s: %v", opening.tenderResume.seedID, err)
		return
	}
	d.blockTenderResume(opening.address, seed, reason)
}
