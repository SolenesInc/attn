package daemon

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	seedWaitDeadlineKind        = "seed_wait_deadline"
	seedWaitDeadlineTick        = time.Minute
	seedWaitDeadlineTickTimeout = 2 * time.Minute
	seedWaitDeadlineSource      = "seed-wait-deadline"
	seedWaitDeadlineHint        = "wait deadline"
	seedWaitWakeNowSource       = "seed-wait-wake-now"
	seedWaitWakeNowHint         = "wake now"
	seedWaitConditionSource     = "seed-wait-condition"
	seedWaitConditionHint       = "wait condition"
	endedWaitShownFor           = 24 * time.Hour
)

type seedWaitRequest struct {
	Cmd             string              `json:"cmd"`
	SeedID          string              `json:"seed_id"`
	ProfileID       *string             `json:"profile_id,omitempty"`
	SourceSessionID *protocol.SessionID `json:"source_session_id,omitempty"`
	garden.WaitRequest
	PullRequestURLs []string
	Stay            bool
	Clear           bool
	WakeNow         bool
}

func (d *Daemon) seedWaitRequest(msg *seedWaitRequest, setter who.Actor) (*protocol.SeedWaitResult, *agentCloseRequest, error) {
	seedID := strings.TrimSpace(msg.SeedID)
	if msg.Clear {
		result, err := d.writeSeedWait(seedID, nil, setter, nil)
		return result, nil, err
	}
	if msg.WakeNow {
		result, err := d.wakeSeedWaitNowAs(seedID, setter)
		return result, nil, err
	}
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return nil, nil, err
	}
	request := msg.WaitRequest
	request.SeedCloses = make([]string, len(msg.SeedCloses))
	for i, ref := range msg.SeedCloses {
		if request.SeedCloses[i], err = d.resolveSeedRef(ref, seed.ProfileID); err != nil {
			return nil, nil, err
		}
		if err := d.requireSeedInProfile(request.SeedCloses[i], seed.ProfileID, false); err != nil {
			return nil, nil, err
		}
	}
	caller := d.profileStore(seed.ProfileID).GetSession(protocol.TrimID(protocol.Deref(msg.SourceSessionID)))
	watched, err := d.waitPullRequests(caller, msg.PullRequestURLs)
	if err != nil {
		return nil, nil, err
	}
	for _, rec := range watched {
		request.PullRequests = append(request.PullRequests, rec.PRID)
	}
	wait, err := garden.ParseWait(seedID, request, setter, d.clock.Now())
	if err != nil {
		return nil, nil, err
	}
	for _, awaited := range wait.SeedsAwaited() {
		target, _, err := d.readSeed(awaited)
		if err != nil {
			return nil, nil, err
		}
		if garden.Closed(target.Status) {
			return nil, nil, protocol.Refuse(protocol.RefusalWrongState, "%s is already %s, so --seed-closes %s would never end the wait", target.ID, target.Status, target.ID)
		}
	}
	if seed.Tender.IsZero() {
		return nil, nil, protocol.Refuse(protocol.RefusalWrongState, "nobody tends %s, so nobody could wake when its wait ends; tend it first: {attn seed tend %s}", seed.ID, seed.ID)
	}
	ownSession := caller != nil && seed.Tender == d.partyOfSession(caller.ID)
	closeSelf := ownSession && !msg.Stay && d.sessionCloseError(caller.ID) == nil
	var closing protocol.SessionID
	if closeSelf {
		closing = caller.ID
		if err := d.unreadWakeRefusal(caller, seed.ID, &wait, watched); err != nil {
			return nil, nil, err
		}
		if err := d.refuseClosingWaitWithHeldAsks(caller.ID, seed.ID); err != nil {
			return nil, nil, err
		}
		if d.on(setting.GardenV2Enabled) {
			if err := d.refuseGrowingSeedsSelfClose(caller, seed.ID); err != nil {
				return nil, nil, err
			}
		}
	}
	if err := d.refuseWaitThatCannotWake(seed, closing); err != nil {
		return nil, nil, err
	}
	result, err := d.writeSeedWait(seedID, &wait, setter, watched)
	if err != nil || !closeSelf {
		return result, nil, err
	}
	return result, &agentCloseRequest{
		SourceSessionID: caller.ID,
		TargetSessionID: string(caller.ID),
		Reason:          garden.TrimReason(fmt.Sprintf("Waiting on %s until %s: %s", seed.ID, wait.Deadline.Format(time.RFC3339), wait.Note)),
		Compact:         protocol.Ptr(d.conversation(caller.ID).CanCompact() == nil),
	}, nil
}

func (d *Daemon) waitPullRequests(caller *protocol.Session, urls []string) ([]store.SessionPullRequestRecord, error) {
	if len(urls) == 0 {
		return nil, nil
	}
	if caller == nil {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "--pr watches the pull request from the session that sets the wait; run it inside an attn session")
	}
	records := make([]store.SessionPullRequestRecord, 0, len(urls))
	for _, url := range urls {
		rec, err := d.sessionPullRequestIdentity(caller.ID, caller.ID, url)
		if err != nil {
			return nil, protocol.Refuse(protocol.RefusalInvalidInput, "--pr %s: %v", url, err)
		}
		records = append(records, rec)
	}
	return records, nil
}

func (d *Daemon) writeSeedWait(seedID string, wait *garden.Wait, setter who.Actor, watched []store.SessionPullRequestRecord) (*protocol.SeedWaitResult, error) {
	schema, err := d.seedsCollection()
	if err != nil {
		return nil, err
	}
	if wait != nil {
		pausepoint.At(pausepoint.SeedWaitSaving)
	}
	const attempts = 3
	for range attempts {
		seed, doc, err := d.readSeed(seedID)
		if err != nil {
			return nil, err
		}
		current, err := d.seedWait(seed)
		if err != nil {
			return nil, err
		}
		if wait == nil && current == nil {
			return &protocol.SeedWaitResult{Seed: d.seedWire(seed, doc)}, nil
		}
		if wait != nil && seed.Status != garden.StatusGrowing {
			return nil, protocol.Refuse(protocol.RefusalWrongState,
				"%s is %s; only a growing seed waits, because a wait keeps its tender's claim", seed.ID, seed.Status)
		}
		if err := d.checkSeedStanding(seed, setter, "set, wake or clear its wait"); err != nil {
			return nil, err
		}
		change := seedChange{author: setter}
		change.cause, _ = d.sessionOfActor(setter)
		body := "Ended the wait without waking anyone."
		if wait != nil {
			change.wait = wait
			body = fmt.Sprintf("Waiting until %s%s. The tender wakes then, or sooner on a message to the seed, an answer to an ask about it, an update from a pull request watch addressed to it, or news about the seed or a direct child, with this note:\n%s",
				wait.Deadline.Format(time.RFC3339), awaitedSeedsClause(*wait), wait.Note)
		} else {
			change.end = &garden.WaitEnd{At: d.clock.Now().UTC(), Cause: garden.WaitEndCanceled, Detail: "cleared by " + d.actorView(setter).Name}
		}
		change.entries = []seedMoveNote{{
			Note:              garden.Note{Seed: seed.ID, Kind: garden.NoteKindNote, Body: body, Author: setter},
			CausedBySessionID: change.cause,
		}}
		d.lockGardenRoles()
		written, _, err := d.writeSeedChange(*schema, seed, doc.Rev, change)
		d.unlockGardenRoles()
		if docstore.IsConflict(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		for _, rec := range watched {
			if err := d.watchPullRequestForSeed(rec, seed.ID); err != nil {
				return nil, fmt.Errorf("%s waits, but its pull request %s is not watched for it: %w", seed.ID, rec.URL, err)
			}
		}
		d.unblockTenderResume(seed.ID)
		if wait != nil {
			d.postAwaitedSeedsAlreadyClosed(*wait)
		}
		return &protocol.SeedWaitResult{Seed: d.seedWire(seed, written), Changed: true}, nil
	}
	return nil, protocol.Refuse(protocol.RefusalConflict,
		"%s was rewritten under all %d attempts to save its wait; read it again with `{attn seed show %s}`", seedID, attempts, seedID)
}

func awaitedSeedsClause(wait garden.Wait) string {
	awaited := wait.SeedsAwaited()
	if len(awaited) == 0 {
		return ""
	}
	return ", or until " + strings.Join(awaited, " or ") + " closes"
}

func (d *Daemon) endSeedWait(seedID string, setAt time.Time, end garden.WaitEnd) {
	schema, err := d.seedsCollection()
	if err != nil {
		d.logf("seed wait: end the wait of %s: %v", seedID, err)
		return
	}
	const attempts = 3
	for range attempts {
		seed, doc, err := d.readSeed(seedID)
		if err != nil {
			return
		}
		if row, err := d.store.SeedWait(seedID); err != nil || !row.Open() || !row.SetAt.Equal(setAt) {
			return
		}
		d.lockGardenRoles()
		_, _, err = d.writeSeedChange(*schema, seed, doc.Rev, seedChange{author: who.Attn(), end: &end})
		d.unlockGardenRoles()
		if docstore.IsConflict(err) {
			continue
		}
		if err != nil {
			d.logf("seed wait: end the wait of %s: %v", seedID, err)
		}
		return
	}
}

func (d *Daemon) endWaitsOnRead(read []inbox.Item) {
	ended := map[string]bool{}
	for _, item := range read {
		seedID, seedMail := item.To.TenderOf()
		if !seedMail || ended[seedID] {
			continue
		}
		seed, _, err := d.readSeed(seedID)
		if err != nil {
			continue
		}
		wait, err := d.seedWait(seed)
		if err != nil || wait == nil {
			continue
		}
		end, wakes, err := d.waitEndOf(seed, *wait, item)
		if err != nil {
			d.logf("seed wait: read what %s's mail means for its wait: %v", seedID, err)
			continue
		}
		if !wakes {
			continue
		}
		ended[seedID] = true
		end.Woke = seed.Tender
		d.endSeedWait(seedID, wait.SetAt, end)
	}
}

func (d *Daemon) endWaitsOnReadDeliveries(read []store.InboxDelivery) {
	items := make([]inbox.Item, len(read))
	for i, delivery := range read {
		items[i] = delivery.Item.Item
	}
	d.endWaitsOnRead(items)
}

func (d *Daemon) endWaitsOnReadItems(ids []string) {
	items, err := d.store.InboxItemsByID(ids)
	if err != nil {
		d.logf("seed wait: read the items a ring typed: %v", err)
		return
	}
	d.endWaitsOnRead(items)
}

func (d *Daemon) waitEndOf(seed garden.Seed, wait store.SeedWait, item inbox.Item) (garden.WaitEnd, bool, error) {
	end := garden.WaitEnd{At: d.clock.Now().UTC()}
	switch {
	case item.Kind == inbox.Notice && item.Source == seedWaitDeadlineSource:
		if item.ID != seedWaitDeadlineItemID(seed.ID, wait.Wait) {
			return end, false, nil
		}
		end.Cause = garden.WaitEndDeadline
	case item.Kind == inbox.Notice && item.Source == seedWaitWakeNowSource:
		if item.ID != seedWaitWakeNowItemID(seed.ID, wait.Wait) {
			return end, false, nil
		}
		end.Cause = garden.WaitEndWakeNow
	case item.Kind == inbox.Notice && item.Hint == seedWaitConditionHint:
		if !slices.Contains(wait.SeedsAwaited(), item.Source) {
			return end, false, nil
		}
		end.Cause, end.Detail = garden.WaitEndCondition, item.Source+" closed"
	case item.Kind == inbox.Notice && item.Hint == pullRequestWatchHint:
		end.Cause, end.Detail = garden.WaitEndCondition, "a pull request watch update"
	case item.Kind == inbox.PeerMessage:
		end.Cause = garden.WaitEndMessage
	case item.Kind == inbox.AskAnswer:
		end.Cause, end.Detail = garden.WaitEndAnswer, "the answer to "+item.Source
	case item.Kind == inbox.Notice && item.Source == askDefaultSource:
		end.Cause, end.Detail = garden.WaitEndAnswer, "the default of an ask"
	case item.Kind == inbox.Notice && item.Source == askWithdrawnSource:
		end.Cause, end.Detail = garden.WaitEndAnswer, "ask "+item.Key+" withdrawn"
	case item.Kind == inbox.SurfaceAnswers:
		end.Cause, end.Detail = garden.WaitEndAnswer, "the answers to "+item.Source
	case item.Kind == inbox.ArtifactComments:
		end.Cause, end.Detail = garden.WaitEndAnswer, "the comments on "+item.Source
	case item.Kind == inbox.Notice && item.Notice != nil && item.Notice.Kind == protocol.SupervisorNoticeKindDelegateCheck:
		end.Cause, end.Detail = garden.WaitEndMessage, "the supervisor's check on a delegate"
	case item.Kind == inbox.SeedUpdate:
		about, err := d.newsAboutSeedOrChild(seed.ID, item.Source)
		if err != nil || !about {
			return end, false, err
		}
		end.Cause, end.Detail = garden.WaitEndNews, strings.TrimSpace(item.Source+" "+item.Hint)
	default:
		return end, false, nil
	}
	return end, true, nil
}

func (d *Daemon) newsAboutSeedOrChild(seedID, about string) (bool, error) {
	if about == seedID {
		return true, nil
	}
	child, _, err := d.readSeed(about)
	if refusal := protocol.RefusalOf(err); refusal != nil && *refusal == protocol.RefusalNotFound {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	parent, ok := garden.ParentOf(child)
	return ok && parent == seedID, nil
}

func (d *Daemon) unreadWakeRefusal(session *protocol.Session, seedID string, wait *garden.Wait, watched []store.SessionPullRequestRecord) error {
	waiting, err := d.store.OpenWaitsTendedBy(session.ProfileID, d.partyOfSession(session.ID))
	if err != nil {
		return err
	}
	check := map[string]*garden.Wait{}
	if seedID != "" {
		check[seedID] = wait
	}
	for _, id := range waiting {
		if _, seen := check[id]; !seen {
			check[id] = nil
		}
	}
	for id, next := range check {
		var moving []store.SessionPullRequestRecord
		if id == seedID {
			moving = watched
		}
		unread, err := d.unreadWakes(id, next, moving)
		if err != nil {
			return err
		}
		if unread > 0 {
			return protocol.Refuse(protocol.RefusalWrongState,
				"%s has %d unread item(s) in its mailbox that would end its wait at once, and a session never closes on mail it has not read; read them with `{attn agent inbox}`, then wait", id, unread)
		}
	}
	return nil
}

func (d *Daemon) unreadWakes(seedID string, next *garden.Wait, watched []store.SessionPullRequestRecord) (int, error) {
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return 0, err
	}
	var wait store.SeedWait
	if next != nil {
		wait = store.SeedWait{ProfileID: seed.ProfileID, Tender: seed.Tender, Wait: *next}
	} else {
		open, err := d.seedWait(seed)
		if err != nil || open == nil {
			return 0, err
		}
		wait = *open
	}
	seedMail := who.ToTenderOf(seedID)
	deliveries, err := d.store.UnreadInboxDeliveries(seedMail)
	if err != nil {
		return 0, err
	}
	unread := 0
	for _, delivery := range deliveries {
		_, wakes, err := d.waitEndOf(seed, wait, delivery.Item.Item)
		if err != nil {
			return 0, err
		}
		if wakes {
			unread++
		}
	}
	var migrating map[who.Address]map[string]bool
	for _, rec := range watched {
		held, holds := d.heldPullRequestWatch(rec)
		if !holds || held.To == seedMail {
			continue
		}
		if migrating == nil {
			migrating = map[who.Address]map[string]bool{}
		}
		if migrating[held.To] == nil {
			migrating[held.To] = map[string]bool{}
		}
		migrating[held.To][rec.PRID] = true
	}
	for from, prIDs := range migrating {
		heldDeliveries, err := d.store.UnreadInboxDeliveries(from)
		if err != nil {
			return 0, err
		}
		for _, delivery := range heldDeliveries {
			if delivery.Item.Kind != inbox.Notice || !prIDs[delivery.Item.Source] {
				continue
			}
			_, wakes, err := d.waitEndOf(seed, wait, delivery.Item.Item)
			if err != nil {
				return 0, err
			}
			if wakes {
				unread++
			}
		}
	}
	return unread, nil
}

func (d *Daemon) registerSeedWaitDeadlineCron(runner *jobs.Runner) {
	if err := runner.RegisterCron(
		seedWaitDeadlineKind,
		seedWaitDeadlineTick,
		d.seedWaitDeadlineHandler,
		jobs.HandlerConfig{Timeout: seedWaitDeadlineTickTimeout},
	); err != nil {
		d.logf("seed waits: register the deadline tick: %v", err)
	}
}

func (d *Daemon) seedWaitDeadlineHandler(context.Context, *jobs.Job) (any, error) {
	d.postDueSeedWaitDeadlines(d.clock.Now())
	return nil, nil
}

func (d *Daemon) postDueSeedWaitDeadlines(now time.Time) {
	if d.isRecovering() {
		return
	}
	release, held := d.life.Hold("postDueSeedWaitDeadlines")
	if !held {
		return
	}
	defer release()
	due, err := d.store.DueSeedWaits(now)
	if err != nil {
		d.logf("seed waits: list the waits past their deadline: %v", err)
		return
	}
	for _, seedID := range due {
		if err := d.postSeedWaitDeadline(seedID); err != nil {
			d.logf("seed waits: post the deadline of %s: %v", seedID, err)
		}
	}
}

func (d *Daemon) postSeedWaitDeadline(seedID string) error {
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return err
	}
	row, err := d.store.SeedWait(seedID)
	if err != nil || !row.Open() {
		return err
	}
	pausepoint.At(pausepoint.SeedWaitRead)
	wait := waitOf(seed, row)
	if wait == nil {
		cause := garden.WaitEndNewTender
		if seed.Status != garden.StatusGrowing {
			cause = garden.WaitEndSeedClosed
		}
		d.endSeedWait(seedID, row.SetAt, garden.WaitEnd{At: d.clock.Now().UTC(), Cause: cause})
		return nil
	}
	_, err = d.postWaitWake(seedID, wait.SetAt, seedWaitDeadlineItem(seed, wait.Wait, d.actorView(wait.SetBy).Name), false, seedWaitWakeNowItemID(seed.ID, wait.Wait))
	return err
}

func (d *Daemon) wakeSeedWaitNow(seedID string) error {
	_, err := d.wakeSeedWaitNowAs(seedID, who.User())
	return err
}

func (d *Daemon) wakeSeedWaitNowAs(seedID string, setter who.Actor) (*protocol.SeedWaitResult, error) {
	seed, doc, err := d.readSeed(seedID)
	if err != nil {
		return nil, err
	}
	if err := d.checkSeedStanding(seed, setter, "set, wake or clear its wait"); err != nil {
		return nil, err
	}
	wait, err := d.seedWait(seed)
	if err != nil {
		return nil, err
	}
	if wait == nil {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "%s no longer waits", seed.ID)
	}
	by := ""
	if _, isParty := setter.Party(); isParty {
		by = d.actorView(setter).Name
	} else if _, isClient := setter.Client(); isClient {
		by = d.actorView(setter).Name
	}
	d.unblockTenderResume(seed.ID)
	posted, err := d.postWaitWake(seed.ID, wait.SetAt, seedWaitWakeNowItem(seed, wait.Wait, by), true, "")
	if err != nil {
		return nil, err
	}
	if updated, updatedDoc, err := d.readSeed(seed.ID); err == nil {
		seed, doc = updated, updatedDoc
	}
	return &protocol.SeedWaitResult{Seed: d.seedWire(seed, doc), Changed: posted}, nil
}

func (d *Daemon) handleSeedWaitEndWS(client *wsClient, msg *protocol.SeedWaitEndMessage) {
	reply := protocol.SeedWaitEndResultMessage{
		Event:     protocol.EventSeedWaitEndResult,
		RequestID: msg.RequestID,
	}
	var (
		res *protocol.SeedWaitResult
		err error
	)
	switch msg.Action {
	case protocol.SeedWaitEndActionWakeNow:
		res, err = d.wakeSeedWaitNowAs(msg.SeedID, client.caller)
	case protocol.SeedWaitEndActionCancel:
		res, err = d.writeSeedWait(msg.SeedID, nil, client.caller, nil)
	default:
		err = protocol.Refuse(protocol.RefusalInvalidInput, "%q is not a way to end a wait; wake_now or cancel", msg.Action)
	}
	if err != nil {
		reply.Error = protocol.Ptr(err.Error())
	} else {
		reply.Success = true
		reply.Seed = &res.Seed
	}
	d.sendToClient(client, reply)
}

func (d *Daemon) postWaitWake(seedID string, setAt time.Time, item inbox.Item, replace bool, existingWakeID string) (bool, error) {
	beforeSave := d.clock.Now()
	posted, err := d.store.PostWaitWake(item, seedID, setAt, d.clock.Wall(), replace, existingWakeID)
	if err != nil || !posted {
		return false, err
	}
	d.deliverSavedInbox(item.To, item.ID, beforeSave)
	return true, nil
}

func seedWaitWakeNowItemID(seedID string, wait garden.Wait) string {
	return uuid.NewSHA1(uuid.NameSpaceURL, []byte(strings.Join([]string{
		seedWaitWakeNowSource, seedID, wait.SetAt.Format(time.RFC3339Nano),
	}, "\x00"))).String()
}

func seedWaitWakeNowItem(seed garden.Seed, wait garden.Wait, by string) inbox.Item {
	actor := "The user"
	if by != "" {
		actor = by
	}
	text := fmt.Sprintf("%s woke the wait on seed %s %q now, before its deadline, %s. Its note:\n%s", actor, seed.ID, seed.Title, wait.Deadline.Format(time.RFC3339), wait.Note)
	return inbox.Item{
		ID: seedWaitWakeNowItemID(seed.ID, wait), To: who.ToTenderOf(seed.ID), Kind: inbox.Notice,
		Key: garden.WaitWakeKey, Source: seedWaitWakeNowSource, Hint: seedWaitWakeNowHint, Text: text,
	}
}

func seedWaitDeadlineItemID(seedID string, wait garden.Wait) string {
	return uuid.NewSHA1(uuid.NameSpaceURL, []byte(strings.Join([]string{
		seedWaitDeadlineSource, seedID, wait.SetAt.Format(time.RFC3339Nano), wait.Deadline.Format(time.RFC3339),
	}, "\x00"))).String()
}

func seedWaitDeadlineItem(seed garden.Seed, wait garden.Wait, setBy string) inbox.Item {
	text := fmt.Sprintf("The wait on seed %s %q reached its deadline, %s", seed.ID, seed.Title, wait.Deadline.Format(time.RFC3339))
	if setBy != "" {
		text += ", set by " + setBy
	}
	text += "."
	if awaited := wait.SeedsAwaited(); len(awaited) > 0 {
		text += " " + strings.Join(awaited, " and ") + " did not close before it."
	}
	text += " Nothing else ended the wait first. Its note:\n" + wait.Note
	return inbox.Item{
		ID: seedWaitDeadlineItemID(seed.ID, wait), To: who.ToTenderOf(seed.ID), Kind: inbox.Notice,
		Key: garden.WaitWakeKey, Source: seedWaitDeadlineSource, Hint: seedWaitDeadlineHint, Text: text,
	}
}

func (d *Daemon) settleSeedWaits() {
	waits, err := d.store.SeedWaits(d.clock.Now())
	if err != nil {
		d.logf("seed waits: list the open waits: %v", err)
		return
	}
	for _, wait := range waits {
		if wait.Open() {
			d.postAwaitedSeedsAlreadyClosed(wait.Wait)
		}
	}
}

func (d *Daemon) postAwaitedSeedsAlreadyClosed(wait garden.Wait) {
	for _, awaited := range wait.SeedsAwaited() {
		seed, _, err := d.readSeed(awaited)
		if err != nil {
			d.logf("seed waits: look whether %s closed: %v", awaited, err)
			continue
		}
		d.postAwaitedSeedClosed(seed)
	}
}

func (d *Daemon) postAwaitedSeedClosed(closed garden.Seed) {
	if !garden.Closed(closed.Status) {
		return
	}
	waiting, err := d.store.WaitsNaming(closed.ID)
	if err != nil {
		d.logf("seed waits: list the waits on %s closing: %v", closed.ID, err)
		return
	}
	for _, seedID := range waiting {
		row, err := d.store.SeedWait(seedID)
		if err != nil || !row.Open() {
			continue
		}
		id := uuid.NewSHA1(uuid.NameSpaceURL, []byte(strings.Join([]string{
			seedWaitConditionSource, seedID, row.SetAt.Format(time.RFC3339Nano), closed.ID,
		}, "\x00"))).String()
		text := fmt.Sprintf("%s %q was %s, which the wait on seed %s waited for.", closed.ID, closed.Title, closed.Status, seedID)
		if reason := strings.TrimSpace(closed.Reason); reason != "" {
			text += " Its reason: " + reason
		}
		item := inbox.Item{ID: id, To: who.ToTenderOf(seedID), Kind: inbox.Notice, Source: closed.ID, Hint: seedWaitConditionHint, Text: text}
		if _, err := d.store.PutInbox(item, d.clock.Wall()); err != nil {
			d.logf("seed waits: tell %s that %s closed: %v", seedID, closed.ID, err)
			continue
		}
		d.kickInboxAfterCommit(item.To)
	}
}

func waitOf(seed garden.Seed, row *store.SeedWait) *store.SeedWait {
	if !row.Open() || seed.Status != garden.StatusGrowing || row.Tender != seed.Tender {
		return nil
	}
	return row
}

func (d *Daemon) seedWait(seed garden.Seed) (*store.SeedWait, error) {
	row, err := d.store.SeedWait(seed.ID)
	if err != nil {
		return nil, err
	}
	return waitOf(seed, row), nil
}

func (g gardenRead) waitView(seed garden.Seed) *protocol.SeedWaitView {
	row, found := g.parties.waits[seed.ID]
	if !found {
		return nil
	}
	open := waitOf(seed, &row) != nil
	if !open && row.Ended == nil {
		return nil
	}
	view := &protocol.SeedWaitView{
		Note:         row.Note,
		Deadline:     row.Deadline.UTC().Format(time.RFC3339),
		Conditions:   make([]protocol.SeedWaitCondition, len(row.Conditions)),
		SetAt:        formatGardenTime(row.SetAt),
		SetBy:        g.parties.actor(row.SetBy),
		Wakes:        g.waitWakes(seed.Tender),
		PullRequests: make([]protocol.SeedWatchedPullRequest, 0, len(g.watches[seed.ID])),
	}
	for i, c := range row.Conditions {
		view.Conditions[i] = protocol.SeedWaitCondition{Kind: c.Kind, Target: c.Target}
	}
	if row.Ended != nil {
		view.Ended = &protocol.SeedWaitEnd{At: formatGardenTime(row.Ended.At), Cause: row.Ended.Cause}
		if row.Ended.Detail != "" {
			view.Ended.Detail = protocol.Ptr(row.Ended.Detail)
		}
		if !row.Ended.Woke.IsZero() {
			view.Ended.Woke = protocol.Ptr(g.parties.view(row.Ended.Woke))
		}
		return view
	}
	for _, w := range g.watches[seed.ID] {
		view.PullRequests = append(view.PullRequests, protocol.SeedWatchedPullRequest{
			PRID: w.Watch.PRID, URL: w.Record.URL, State: w.Record.State, ReadinessState: w.Watch.ReadinessState,
		})
	}
	if blocked := g.daemon.tenderResumeBlockedBy(seed.ID, &row); blocked != "" {
		view.ResumeBlocked = protocol.Ptr(blocked)
	}
	view.Tender = g.waitingTender(seed.Tender)
	view.Check = g.daemon.wakeCheck(seed, g.parties, row.Wait, g.watches[seed.ID])
	return view
}

func (g gardenRead) waitWakes(tender who.Party) protocol.SeedWaitWakes {
	if _, member := tender.Member(); member {
		return protocol.SeedWaitWakesMember
	}
	if sessionID, isSession := tender.Session(); isSession && g.parties.sessions[sessionID].open {
		return protocol.SeedWaitWakesOpenSession
	}
	return protocol.SeedWaitWakesClosedSession
}

func (g gardenRead) waitingTender(tender who.Party) *protocol.WaitTender {
	entry := g.daemon.closedSessionOf(g.parties, tender)
	if entry == nil {
		return nil
	}
	sessionID := entry.ID
	view := &protocol.WaitTender{SessionID: sessionID, Label: entry.Label, Agent: entry.Agent}
	dispatchers := g.daemon.gardenDispatchersBySession()
	if dispatcher, dispatched := dispatchers[sessionID]; dispatched {
		view.Dispatcher = protocol.Ptr(g.parties.actor(dispatcher))
		view.DispatcherSessionID, view.ClosedDispatchers = g.daemon.chainAbove(dispatcher, dispatchers, g.parties)
	}
	return view
}

func (d *Daemon) closedSessionOf(p parties, party who.Party) *protocol.SessionLedgerEntry {
	sessionID, isSession := party.Session()
	if !isSession || p.sessions[sessionID].open {
		return nil
	}
	entry := d.store.SessionLedgerEntry(sessionID)
	if entry == nil || protocol.Deref(entry.ClosedAt) == "" {
		return nil
	}
	return entry
}

func (d *Daemon) isWaitingTender(p parties, party who.Party) bool {
	for seedID, row := range p.waits {
		if !row.Open() || row.Tender != party {
			continue
		}
		if seed, _, err := d.readSeed(seedID); err == nil && waitOf(seed, &row) != nil {
			return d.closedSessionOf(p, party) != nil
		}
	}
	return false
}

func (d *Daemon) publishWaitViewChanged(addresses ...who.Address) {
	var facts []bus.Event
	for _, a := range addresses {
		if seedID, seedMail := a.TenderOf(); seedMail {
			facts = append(facts, bus.Event{Name: FactSeedWaitViewChanged, Subject: seedID})
		}
	}
	d.publishFacts(facts)
}

func (d *Daemon) anyOpenSeedWait() bool {
	waiting, err := d.store.AnyOpenSeedWait()
	if err != nil {
		d.logf("seed wait: look for open waits to refresh their wake checks: %v", err)
		return false
	}
	return waiting
}

func (d *Daemon) seedWaitOpen(seedID string) bool {
	row, err := d.store.SeedWait(seedID)
	if err != nil {
		d.logf("seed wait: read the wait of %s to refresh the garden: %v", seedID, err)
		return false
	}
	return row.Open()
}

func (d *Daemon) projectWakeChecks() {
	if d.anyOpenSeedWait() {
		d.projectGardenSeeds()
	}
}

func (d *Daemon) projectWaitViewChanged(seedID string) {
	if d.seedWaitOpen(seedID) {
		d.projectGardenSeeds()
	}
}

func (g gardenRead) waiting(seeds []garden.Seed) []garden.Seed {
	var out []garden.Seed
	for _, seed := range seeds {
		if g.parties.waiting(seed) {
			out = append(out, seed)
		}
	}
	return out
}
