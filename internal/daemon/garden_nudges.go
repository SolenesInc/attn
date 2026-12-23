package daemon

import (
	"fmt"
	"sort"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) seedUnblocked(seedID string) ([]garden.Seed, []protocol.Seed) {
	if d.store == nil {
		return nil, nil
	}
	read, err := d.readGarden()
	if err != nil {
		d.logf("garden bell: reading the graph to see what %s unblocked: %v", seedID, err)
		return nil, nil
	}
	unblocked := garden.Unblocks(read.seeds, seedID)
	return unblocked, read.wire(unblocked)
}

func (d *Daemon) seedTenderMember(seed garden.Seed) (crew.Member, bool, error) {
	key, ok := seed.Tender.Member()
	if !ok {
		return crew.Member{}, false, nil
	}
	return d.crewMemberIn(seed.ProfileID, crew.KeyRefPrefix+key.String())
}

func (d *Daemon) gardenTenderSession(seed garden.Seed) (string, error) {
	sessionID, _ := seed.Tender.Session()
	if key, member := seed.Tender.Member(); member {
		var err error
		sessionID, err = d.crewSessionBoundTo(key.String())
		if err != nil {
			return "", err
		}
	}
	if sessionID == "" {
		return "", nil
	}
	if d.store != nil && (d.store.Get(sessionID) != nil || d.store.DelegationSessionReserved(sessionID)) {
		profiles, err := d.store.GardenSessionProfileIDs([]protocol.SessionID{sessionID})
		if err != nil {
			return "", err
		}
		if profiles[sessionID] != seed.ProfileID {
			return "", nil
		}
		return string(sessionID), nil
	}
	return "", nil
}

func (d *Daemon) tenderOfRecord(seed garden.Seed, parties parties) (who.Party, error) {
	if _, member := seed.Tender.Member(); member {
		member, found, err := d.seedTenderMember(seed)
		if err != nil || !found {
			return who.Party{}, err
		}
		return who.Member(member.Key), nil
	}
	sessionID, err := d.gardenTenderSession(seed)
	if err != nil || sessionID == "" && !parties.waiting(seed) {
		return who.Party{}, err
	}
	return seed.Tender, nil
}

func (d *Daemon) seedWatch(msg *seedWatchRequest) (*protocol.SeedWatchResult, error) {
	verb := "watch"
	watching := !protocol.Deref(msg.Unwatch)
	if !watching {
		verb = "unwatch"
	}
	seed, _, err := d.readSeed(msg.SeedID)
	if err != nil {
		return nil, gardenFailure(verb, err)
	}
	sessionID := protocol.TrimID(msg.SourceSessionID)
	if sessionID == "" || d.profileStore(seed.ProfileID).GetSession(sessionID) == nil {
		return nil, gardenFailure(verb, protocol.Refuse(protocol.RefusalInvalidInput, "watching is for a live attn session; pass --session or run it inside one"))
	}
	result, err := d.setSeedWatch(sessionID, seed.ID, watching)
	if err != nil {
		return nil, gardenFailure(verb, err)
	}
	return result, nil
}

func (d *Daemon) setSeedWatch(sessionID protocol.SessionID, seedID string, watching bool) (*protocol.SeedWatchResult, error) {
	watcher := d.partyOfSession(sessionID)
	if key, member := watcher.Member(); member && watching {
		if retired, ok := d.retiredCrewMember(key.String()); ok {
			return nil, retiredMemberError(retired)
		}
	}
	d.lockGardenRoles()
	defer d.unlockGardenRoles()
	changed, err := d.store.SetGardenSeedWatch(watcher, seedID, watching, d.clock.Wall())
	if err != nil {
		return nil, err
	}
	if !watching {
		if err := d.discardIneligibleGardenSeedBellsLocked(watcher.Address()); err != nil {
			return nil, fmt.Errorf("subscription removed, but queued updates could not be cleared; retry unwatch: %w", err)
		}
	}
	coverage, err := d.seedWatchCoverage(sessionID, seedID)
	if err != nil {
		return nil, err
	}
	return &protocol.SeedWatchResult{SeedID: seedID, Watching: len(coverage) > 0, WatchingVia: coverage, Changed: changed}, nil
}

type gardenSubscriptions struct {
	plots   garden.PlotTree
	watches map[string][]store.SeedWatch
}

func newGardenSubscriptions(plots garden.PlotTree, watches []store.SeedWatch) gardenSubscriptions {
	subscriptions := gardenSubscriptions{plots: plots, watches: map[string][]store.SeedWatch{}}
	for _, watch := range watches {
		subscriptions.watches[watch.SeedID] = append(subscriptions.watches[watch.SeedID], watch)
	}
	return subscriptions
}

func (s gardenSubscriptions) parent(seedID string) (string, bool) {
	seed, known := s.plots.Seed(seedID)
	if !known {
		return "", false
	}
	parent, _ := garden.ParentOf(seed)
	return parent, true
}

func (s gardenSubscriptions) coverage(seedID string) map[who.Party][]string {
	covered, _ := s.coverageChecked(seedID)
	return covered
}

func (s gardenSubscriptions) coverageChecked(seedID string) (map[who.Party][]string, error) {
	covered := map[who.Party][]string{}
	seen := map[string]bool{}
	for at := seedID; at != ""; {
		if seen[at] {
			return nil, fmt.Errorf("garden seed ancestry cycle reaches %s while resolving %s", at, seedID)
		}
		parent, known := s.parent(at)
		if !known {
			break
		}
		seen[at] = true
		for _, watch := range s.watches[at] {
			covered[watch.Watcher] = append(covered[watch.Watcher], at)
		}
		at = parent
	}
	for _, seeds := range covered {
		sort.Strings(seeds)
	}
	return covered, nil
}

func (d *Daemon) readGardenSubscriptions(seedIDs ...string) (gardenSubscriptions, error) {
	all, err := d.rememberedGardenSeeds()
	if err != nil {
		return gardenSubscriptions{}, err
	}
	subscriptions := newGardenSubscriptions(all.plots, nil)
	var lineage []string
	seen := map[string]bool{}
	for _, seedID := range seedIDs {
		for at, known := seedID, true; at != "" && known && !seen[at]; at, known = subscriptions.parent(at) {
			seen[at] = true
			lineage = append(lineage, at)
		}
	}
	watches, err := d.store.GardenSeedWatches(lineage...)
	if err != nil {
		return gardenSubscriptions{}, err
	}
	var sessions []protocol.SessionID
	for _, watch := range watches {
		if id, ok := watch.Watcher.Session(); ok {
			sessions = append(sessions, id)
		}
	}
	sessionProfiles, err := d.store.GardenSessionProfileIDs(sessions)
	if err != nil {
		return gardenSubscriptions{}, err
	}
	eligible := watches[:0]
	for _, watch := range watches {
		seed, ok := all.plots.Seed(watch.SeedID)
		if ok && d.watcherProfileID(watch.Watcher, sessionProfiles) == seed.ProfileID {
			eligible = append(eligible, watch)
		}
	}
	return newGardenSubscriptions(all.plots, eligible), nil
}

func (d *Daemon) seedWatchCoverage(sessionID protocol.SessionID, seedID string) ([]string, error) {
	if protocol.TrimID(sessionID) == "" {
		return []string{}, nil
	}
	subscriptions, err := d.readGardenSubscriptions(seedID)
	if err != nil {
		return nil, err
	}
	coverage := subscriptions.coverage(seedID)[d.partyOfSession(sessionID)]
	if coverage == nil {
		coverage = []string{}
	}
	return coverage, nil
}

func (d *Daemon) watcherProfileID(watcher who.Party, sessionProfiles map[protocol.SessionID]string) string {
	if key, member := watcher.Member(); member {
		return d.crewProfileID(key.String())
	}
	id, _ := watcher.Session()
	return sessionProfiles[id]
}

func (d *Daemon) consumeSeedBell(sessionID protocol.SessionID, seedID string) {
	sessionID = protocol.TrimID(sessionID)
	if sessionID == "" || d.store == nil {
		return
	}
	d.lockGardenRoles()
	addresses, err := d.inboxAddressesOf(sessionID)
	var consumed []who.Address
	var seedMail []store.InboxDelivery
	if err == nil {
		for _, address := range addresses {
			if err = d.discardIneligibleGardenSeedBellsLocked(address); err != nil {
				break
			}
			var unread []store.InboxDelivery
			if _, mailbox := address.TenderOf(); mailbox {
				if unread, err = d.store.UnreadInboxDeliveries(address); err != nil {
					break
				}
			}
			var read bool
			read, err = d.store.ReadGardenSeedInboxItems(address, sessionID, seedID, d.clock.Wall())
			if read {
				consumed = append(consumed, address)
				for _, delivery := range unread {
					if delivery.Item.Kind == inbox.SeedUpdate && delivery.Item.Source == seedID {
						seedMail = append(seedMail, delivery)
					}
				}
			}
			if err != nil {
				break
			}
		}
	}
	d.unlockGardenRoles()
	if err != nil {
		d.logf("garden bell: consuming session=%s seed=%s: %v", sessionID, seedID, err)
		return
	}
	d.endWaitsOnReadDeliveries(seedMail)
	if len(consumed) > 0 {
		d.kickInboxAfterCommit(consumed...)
	}
}
