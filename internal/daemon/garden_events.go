package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const gardenSeedBellConsumer = "garden-seed-bells"

var gardenSeedEvents = sync.OnceValues(func() (*events.Model, events.Vocabulary) {
	model, vocabulary, err := events.BuildGardenModel()
	if err != nil {
		panic(err)
	}
	return model, vocabulary
})

func gardenSeedEventModel() *events.Model {
	model, _ := gardenSeedEvents()
	return model
}

func gardenSeedEventVocabulary() events.Vocabulary {
	_, vocabulary := gardenSeedEvents()
	return vocabulary
}

func (d *Daemon) announceGardenCommit(seqs []int64) {
	if d == nil {
		return
	}
	pausepoint.At(pausepoint.GardenCommitAnnouncing)
	d.coalesceSnapshots(func() {
		if d.eventBus != nil {
			d.eventBus.Announce()
		}
		if d.gardenSeedEventConsumerStarted || d.store == nil {
			return
		}
		for _, seq := range seqs {
			rows, err := d.store.BusEventsSince(seq-1, 1)
			if err != nil || len(rows) != 1 || rows[0].Seq != seq {
				d.logf("Garden seed event %d committed but test-mode handling could not read it: rows=%d err=%v", seq, len(rows), err)
				continue
			}
			row := rows[0]
			if err := d.handleGardenSeedEventWithoutRoleLock(context.Background(), bus.Event{
				Seq: row.Seq, Name: row.Name, Subject: row.Subject, Payload: []byte(row.Payload),
				Source: row.Source, CreatedAt: row.CreatedAt,
			}); err != nil {
				d.logf("Garden seed event %d committed but test-mode handling failed: %v", seq, err)
			}
		}
	})
}

// lockGardenRoles resolves the bells of every seed event already committed, so no role change made
// under the lock reaches the audience of an earlier event; the durable consumer backstops a crash.
func (d *Daemon) lockGardenRoles() {
	d.gardenWatchMu.Lock()
	d.resolveCommittedGardenSeedBells()
}

func (d *Daemon) unlockGardenRoles() {
	d.gardenWatchMu.Unlock()
}

const gardenSeedBellBatch = 256

// resolveCommittedGardenSeedBells runs under the role lock. Receipts make each event's bells
// resolve once, whether here or in the durable consumer.
func (d *Daemon) resolveCommittedGardenSeedBells() {
	if d.store == nil {
		return
	}
	_, head, err := d.store.BusBounds()
	if err != nil {
		d.logf("Garden seed bells were left to the consumer: reading the event log bounds: %v", err)
		return
	}
	if head <= d.gardenBellsResolvedThrough {
		return
	}
	consumer, ok, err := d.store.GetBusConsumer(gardenSeedBellConsumer)
	if err != nil {
		d.logf("Garden seed bells were left to the consumer: reading its cursor: %v", err)
		return
	}
	// A paused consumer (`attn bus disable`) holds its bells until it is enabled again.
	if !ok || !consumer.Enabled {
		return
	}
	after := max(d.gardenBellsResolvedThrough, consumer.Cursor)
	for after < head {
		rows, err := d.store.BusEventsNamedBetween(after, head, "garden.seed.*", gardenSeedBellBatch)
		if err != nil {
			d.logf("Garden seed bells after event %d could not be read: %v", after, err)
			return
		}
		for _, row := range rows {
			if err := d.handleGardenSeedEventWithoutRoleLock(context.Background(), bus.Event{
				Seq: row.Seq, Name: row.Name, Subject: row.Subject, Payload: []byte(row.Payload),
				Source: row.Source, CreatedAt: row.CreatedAt,
			}); err != nil {
				d.logf("Garden seed event %d committed but its bells were left to the consumer: %v", row.Seq, err)
			}
		}
		if len(rows) < gardenSeedBellBatch {
			after = head
		} else {
			after = rows[len(rows)-1].Seq
		}
	}
	d.gardenBellsResolvedThrough = head
}

func firstString(values []string) string {
	if len(values) == 0 {
		return ""
	}
	return strings.TrimSpace(values[0])
}

func gardenSeedLifecycleOccurrence(verb garden.Verb, seedID string, cause seedCause) (events.Occurrence, error) {
	return gardenSeedLifecycleOccurrenceWithAttention(true, verb, seedID, cause)
}

func quietGardenSeedLifecycleOccurrence(verb garden.Verb, seedID string, cause seedCause) (events.Occurrence, error) {
	return gardenSeedLifecycleOccurrenceWithAttention(false, verb, seedID, cause)
}

type seedCause struct {
	session          protocol.SessionID
	by               who.Actor
	notifiedSession  protocol.SessionID
	directlyNotified who.Party
}

func gardenSeedLifecycleOccurrenceWithAttention(attentionRequested bool, verb garden.Verb, seedID string, cause seedCause) (events.Occurrence, error) {
	payload := events.LifecyclePayload{
		AttentionRequested:        attentionRequested,
		CausedBySessionID:         protocol.TrimID(cause.session),
		CausedBy:                  cause.by.String(),
		DirectlyNotifiedSessionID: protocol.TrimID(cause.notifiedSession),
		DirectlyNotified:          cause.directlyNotified.String(),
	}
	switch verb {
	case garden.VerbTend:
		return events.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().Tended, seedID, payload)
	case garden.VerbPark:
		return events.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().Parked, seedID, payload)
	case garden.VerbHarvest:
		return events.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().Harvested, seedID, payload)
	case garden.VerbWither:
		return events.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().Withered, seedID, payload)
	case garden.VerbReplant:
		return events.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().Replanted, seedID, payload)
	default:
		return events.Occurrence{}, fmt.Errorf("no Garden seed lifecycle event is declared for %q", verb)
	}
}

func (d *Daemon) registerGardenSeedEventConsumer() error {
	return d.eventBus.RegisterWithPreDrain(
		gardenSeedBellConsumer,
		bus.Filter{"garden.seed.*"},
		func(_ context.Context, _ bus.Consumer, gap *bus.Gap) error {
			if gap == nil {
				return nil
			}
			return fmt.Errorf(
				"garden seed event history is incomplete: consumer cursor=%d, earliest=%d, head=%d, missed=%d",
				gap.Cursor, gap.Earliest, gap.Head, gap.Missed,
			)
		},
		d.handleGardenSeedEvent,
	)
}

func (d *Daemon) validatePendingGardenSeedBells() error {
	if d.store == nil {
		return nil
	}
	names, err := d.store.PendingGardenSeedBellNames()
	if err != nil {
		return err
	}
	for _, name := range names {
		if err := gardenSeedEventModel().ValidatePendingBell(name); err != nil {
			return fmt.Errorf("garden seed mailbox cannot start: %w", err)
		}
	}
	return nil
}

func (d *Daemon) handleGardenSeedEvent(_ context.Context, event bus.Event) error {
	d.lockGardenRoles()
	defer d.unlockGardenRoles()
	return d.handleGardenSeedEventWithoutRoleLock(context.Background(), event)
}

type gardenSeedEventAudience struct {
	decision  events.Interpreted
	addresses []string
}

func (d *Daemon) gardenSeedEventRecipients(name, subject string, payload []byte) (gardenSeedEventAudience, error) {
	decision, err := gardenSeedEventModel().Interpret(name, subject, payload)
	if err != nil {
		return gardenSeedEventAudience{}, err
	}
	audience := gardenSeedEventAudience{decision: decision}
	if decision.Quiet() {
		return audience, nil
	}
	resolver, err := d.readGardenEventRoles(subject)
	if err != nil {
		return gardenSeedEventAudience{}, err
	}
	audience.addresses, err = gardenSeedEventModel().Recipients(subject, decision, resolver)
	return audience, err
}

func (d *Daemon) handleGardenSeedEventWithoutRoleLock(_ context.Context, event bus.Event) error {
	audience, err := d.gardenSeedEventRecipients(event.Name, event.Subject, event.Payload)
	if err != nil {
		return err
	}
	decision, recipients := audience.decision, audience.addresses
	text := ""
	if len(recipients) > 0 {
		if text, err = d.gardenSeedEventText(event); err != nil {
			return err
		}
	}
	deliveries := make([]store.GardenSeedBellDelivery, len(recipients))
	for i, recipient := range recipients {
		address, err := who.ParseAddress(recipient)
		if err != nil {
			return err
		}
		deliveries[i] = store.GardenSeedBellDelivery{To: address, ItemID: uuid.NewString()}
	}
	rung, _, err := d.store.HandleGardenSeedEvent(
		event.Seq, event.Subject, events.Change(event.Name), text, decision.BellName(), deliveries, time.Now(),
	)
	if err != nil {
		return err
	}
	for _, address := range rung {
		to, err := who.ParseAddress(address)
		if err != nil {
			return err
		}
		d.kickInboxAfterCommit(to)
	}
	return nil
}

func (d *Daemon) gardenSeedEventText(event bus.Event) (string, error) {
	if event.Name != events.NameNoteAdded {
		return "", nil
	}
	var payload events.NoteAddedPayload
	if err := json.Unmarshal(event.Payload, &payload); err != nil {
		return "", err
	}
	schema, err := d.notesCollection()
	if err != nil {
		return "", err
	}
	doc, found, err := d.store.GetDocument(*schema, payload.NoteID)
	if err != nil || !found {
		return "", err
	}
	note, err := garden.DecodeNote(doc.Body)
	if err != nil || note.Kind != garden.NoteKindCheck {
		return "", err
	}
	return d.checkNoteInboxText(note), nil
}

type gardenEventRoles struct {
	daemon        *Daemon
	parties       parties
	subscriptions gardenSubscriptions
	forRetention  bool
}

func (d *Daemon) readGardenEventRoles(seedIDs ...string) (gardenEventRoles, error) {
	subscriptions, err := d.readGardenSubscriptions(seedIDs...)
	if err != nil {
		return gardenEventRoles{}, err
	}
	parties, err := d.readParties()
	if err != nil {
		return gardenEventRoles{}, err
	}
	return gardenEventRoles{daemon: d, parties: parties, subscriptions: subscriptions}, nil
}

func (r gardenEventRoles) ResolveSeedRole(seedID string, role events.Role) ([]string, error) {
	if _, exists := r.subscriptions.plots.Seed(seedID); !exists {
		schema, err := r.daemon.seedsCollection()
		if err != nil {
			return nil, fmt.Errorf("read seed %s for Garden bell eligibility: %w", seedID, err)
		}
		doc, found, err := r.daemon.store.GetDocument(*schema, seedID)
		if err != nil {
			return nil, fmt.Errorf("read seed %s for Garden bell eligibility: %w", seedID, err)
		}
		if !found {
			return nil, nil
		}
		if _, err := garden.Decode(doc.Body); err != nil {
			return nil, fmt.Errorf("read seed %s for Garden bell eligibility: %w", seedID, err)
		}
		return nil, fmt.Errorf("seed %s is absent from the Garden role snapshot", seedID)
	}
	switch role {
	case events.CoveringTenders:
		var addresses []string
		seen := map[string]bool{seedID: true}
		for at, _ := r.subscriptions.parent(seedID); at != ""; at, _ = r.subscriptions.parent(at) {
			if seen[at] {
				return nil, fmt.Errorf("garden seed ancestry cycle reaches %s while resolving %s", at, seedID)
			}
			seen[at] = true
			plot, _ := r.subscriptions.plots.Seed(at)
			if !r.parties.claimHolds(plot) {
				continue
			}
			tenders, err := r.ResolveSeedRole(at, events.CurrentTender)
			if err != nil {
				return nil, err
			}
			addresses = append(addresses, tenders...)
		}
		return addresses, nil
	case events.CurrentTender:
		seed, exists := r.subscriptions.plots.Seed(seedID)
		if !exists {
			return nil, nil
		}
		seedMailbox := who.ToTenderOf(seed.ID).String()
		if _, member := seed.Tender.Member(); member {
			member, found, err := r.daemon.seedTenderMember(seed)
			if err != nil || !found {
				return nil, err
			}
			memberMailbox := who.Member(member.Key).Address().String()
			switch {
			case r.forRetention:
				return []string{memberMailbox, seedMailbox}, nil
			case r.parties.waiting(seed):
				return []string{seedMailbox}, nil
			default:
				return []string{memberMailbox}, nil
			}
		}
		sessionID, err := r.daemon.gardenTenderSession(seed)
		if err != nil || sessionID == "" && !r.parties.waiting(seed) {
			return nil, err
		}
		return []string{seedMailbox}, nil
	case events.CoveringWatchers:
		coverage, err := r.subscriptions.coverageChecked(seedID)
		if err != nil {
			return nil, err
		}
		addresses := make([]string, 0, len(coverage))
		for watcher := range coverage {
			if sessionID, session := watcher.Session(); session && r.daemon.store.Get(sessionID) == nil && !r.daemon.store.DelegationSessionReserved(sessionID) {
				continue
			}
			addresses = append(addresses, watcher.Address().String())
		}
		return addresses, nil
	default:
		return nil, fmt.Errorf("unsupported Garden seed audience role %d", role)
	}
}

func (d *Daemon) discardIneligibleGardenSeedBellsLocked(to who.Address) error {
	items, err := d.store.UnreadGardenSeedMailboxItems(to)
	if err != nil {
		return err
	}
	if len(items) == 0 {
		return nil
	}
	seedIDs := make([]string, len(items))
	for i, item := range items {
		seedIDs[i] = item.SeedID
	}
	resolver, err := d.readGardenEventRoles(seedIDs...)
	if err != nil {
		return err
	}
	resolver.forRetention = true
	var discarded []string
	for _, item := range items {
		eligible, err := gardenSeedEventModel().RecipientEligible(item.BellName, item.SeedID, to.String(), resolver)
		if err != nil {
			return err
		}
		if !eligible {
			discarded = append(discarded, item.SeedID)
		}
	}
	for _, seedID := range discarded {
		if err := d.withdrawFromInbox(to, inbox.SeedUpdate, seedID); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) discardAllIneligibleGardenSeedBellsLocked() error {
	items, err := d.store.PendingGardenSeedMailboxItems()
	if err != nil {
		return err
	}
	recipients := map[who.Address]bool{}
	for _, item := range items {
		recipients[item.To] = true
	}
	for sessionID := range recipients {
		if err := d.discardIneligibleGardenSeedBellsLocked(sessionID); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) invalidateGardenSeedParties(reason string) {
	if d == nil || d.store == nil {
		return
	}
	d.lockGardenRoles()
	err := d.discardAllIneligibleGardenSeedBellsLocked()
	d.unlockGardenRoles()
	if err != nil {
		d.logf("Garden seed mailbox invalidation after %s: %v", reason, err)
	}
}

func (r gardenEventRoles) SessionReads(sessionID protocol.SessionID, recipient string) bool {
	address, err := who.ParseAddress(recipient)
	if err != nil {
		return false
	}
	if seedID, mailbox := address.TenderOf(); mailbox {
		seed, known := r.subscriptions.plots.Seed(seedID)
		if !known {
			return false
		}
		address = seed.Tender.Address()
	}
	return slices.Contains(r.daemon.inboxRoleAddresses(sessionID), address)
}
