package daemon

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/viewlang/catalog"
)

// dataSetKey names one data set as one profile sees it, or the store name of
// the profile's kept view view.
type dataSetKey struct {
	profileID string
	name      string
	view      string
}

type heldDataSet struct {
	values   json.RawMessage
	failure  string
	revision int
	next     time.Time
}

// dataSets holds the data sets that shown views name, shaped for the profile
// each is shown in, and reshapes them when a fact arrives or a set's next
// change comes. A set that reads as it did keeps its revision, so its tiles
// are sent nothing.
type dataSets struct {
	mu               sync.Mutex
	wake             chan struct{}
	wanted           map[dataSetKey]bool
	dirty            map[dataSetKey]bool
	held             map[dataSetKey]heldDataSet
	revisions        int
	rateLimitedUntil string
}

func newDataSets() dataSets {
	return dataSets{
		wake:   make(chan struct{}, 1),
		wanted: map[dataSetKey]bool{},
		dirty:  map[dataSetKey]bool{},
		held:   map[dataSetKey]heldDataSet{},
	}
}

func (sets *dataSets) nudge() {
	select {
	case sets.wake <- struct{}{}:
	default:
	}
}

// want takes the sets the shown views need now, forgets the others, and
// reshapes when one is new.
func (sets *dataSets) want(wanted map[dataSetKey]bool) {
	sets.mu.Lock()
	defer sets.mu.Unlock()
	fresh := false
	for key := range wanted {
		if !sets.wanted[key] {
			sets.dirty[key] = true
			fresh = true
		} else if _, has := sets.held[key]; !has {
			sets.dirty[key] = true
			fresh = true
		}
	}
	for key := range sets.held {
		if !wanted[key] {
			delete(sets.held, key)
		}
	}
	for key := range sets.dirty {
		if !wanted[key] {
			delete(sets.dirty, key)
		}
	}
	sets.wanted = wanted
	if fresh {
		sets.nudge()
	}
}

func (sets *dataSets) dirtySet(profileID, name string) {
	sets.mu.Lock()
	marked := false
	for key := range sets.wanted {
		if key.view == "" && key.name == name && (profileID == "" || key.profileID == profileID) {
			sets.dirty[key] = true
			marked = true
		}
	}
	sets.mu.Unlock()
	if marked {
		sets.nudge()
	}
}

func (sets *dataSets) dirtyView(profileID, view string) {
	sets.mu.Lock()
	marked := false
	for key := range sets.wanted {
		if key.view == view && (profileID == "" || key.profileID == profileID) {
			sets.dirty[key] = true
			marked = true
		}
	}
	sets.mu.Unlock()
	if marked {
		sets.nudge()
	}
}

var dataSetBusFilter = bus.Filter{
	FactSessionRegistered,
	FactSessionReregistered,
	FactSessionStateChanged,
	FactSessionTitleChanged,
	FactSessionRenamed,
	FactSessionUnregistered,
	FactSessionClosed,
	FactSessionRespawned,
	FactSessionTerminated,
	FactSessionBranchChanged,
	FactSessionReconciled,
	FactSessionPTYExited,
	FactSessionActivityChanged,
	FactSessionLiveChanged,
	FactWorktreeSessionsRemoved,
	FactProfileArrangementChanged,
	FactPRAppeared,
	FactPRUpdated,
	FactPRDisappeared,
	FactPRMuteChanged,
	FactPRVisited,
	FactPRHeatChanged,
	FactPRDetailsChanged,
	FactRepoMuteChanged,
	FactAuthorMuteChanged,
	FactRateLimited,
	FactGitHubHostAdded,
	FactGitHubHostRemoved,
	FactOutpostChanged,
	FactWorktreeCreated,
	FactWorktreeDeleted,
	FactSettingChanged,
	FactPluginInstalled,
	FactPluginUninstalled,
	FactPluginConnected,
	FactPluginDisconnected,
	FactPluginHealthChanged,
	FactPluginDriverRegistered,
	FactAutomationChanged,
	FactAskOpened,
	FactAskClosed,
	FactAskAmended,
	FactDocumentChanged,
	FactDocumentCollectionRemoved,
	FactDocumentCollectionRedeclared,
	FactSeedWaitViewChanged,
	FactSeedAuthorizationTyped,
	factConversationKeptChanged,
	FactCrewRegistered,
	FactCrewBound,
	FactCrewReleased,
	FactCrewUpdated,
}

func (d *Daemon) subscribeDataSetFacts() {
	d.dataSetsUnsubscribe = d.eventBus.Subscribe(dataSetBusFilter, d.dataSetFactArrived)
}

func (d *Daemon) unsubscribeDataSetFacts() {
	if d.dataSetsUnsubscribe != nil {
		d.dataSetsUnsubscribe()
		d.dataSetsUnsubscribe = nil
	}
}

func (d *Daemon) dataSetFactArrived(ev bus.Event) {
	sets := &d.dataSets
	if ev.Name == FactRateLimited {
		if window, ok := decodeFact[rateLimitWindow](d, ev); ok {
			sets.mu.Lock()
			sets.rateLimitedUntil = window.ResetAt
			sets.mu.Unlock()
		}
	}
	sets.mu.Lock()
	marked := false
	for key := range sets.wanted {
		if factAffectsDataSet(ev, key) {
			sets.dirty[key] = true
			marked = true
		}
	}
	sets.mu.Unlock()
	if marked {
		sets.nudge()
	}
}

func factAffectsDataSet(ev bus.Event, key dataSetKey) bool {
	if key.view != "" {
		switch ev.Name {
		case FactDocumentChanged, FactDocumentCollectionRemoved, FactDocumentCollectionRedeclared:
			target := docstore.Target(viewStoresNamespace+key.profileID, key.view+"_"+key.name)
			return ev.Subject == target || strings.HasPrefix(ev.Subject, target+"/")
		default:
			return false
		}
	}
	switch ev.Name {
	case FactDocumentChanged, FactDocumentCollectionRemoved, FactDocumentCollectionRedeclared:
		if isGardenSeedsFact(ev.Subject) {
			return key.name == "seeds" || key.name == "sessions" || key.name == "asks"
		}
		if isGardenBedsFact(ev.Subject) {
			return key.name == "seeds" || key.name == "sessions"
		}
		return false
	case FactProfileArrangementChanged:
		return key.name == "sessions" && (ev.Subject == "" || ev.Subject == key.profileID)
	case FactPRAppeared, FactPRUpdated, FactPRDisappeared, FactPRMuteChanged, FactPRVisited, FactPRHeatChanged, FactPRDetailsChanged,
		FactRepoMuteChanged, FactAuthorMuteChanged, FactRateLimited, FactGitHubHostAdded, FactGitHubHostRemoved:
		return key.name == "pull-requests"
	case FactAskOpened, FactAskClosed, FactAskAmended:
		return key.name == "asks" || key.name == "sessions"
	case FactSeedWaitViewChanged, factConversationKeptChanged:
		return key.name == "seeds" || key.name == "sessions" || key.name == "asks"
	case FactSeedAuthorizationTyped:
		return key.name == "seeds" || key.name == "sessions"
	case FactOutpostChanged, FactWorktreeCreated, FactWorktreeDeleted, FactAutomationChanged, FactSessionActivityChanged, FactSessionBranchChanged:
		return key.name == "sessions"
	case FactSessionRegistered, FactSessionReregistered, FactSessionTitleChanged, FactSessionRenamed,
		FactSessionUnregistered, FactSessionClosed, FactSessionTerminated, FactSessionReconciled, FactWorktreeSessionsRemoved,
		FactCrewRegistered, FactCrewBound, FactCrewReleased, FactCrewUpdated:
		return key.name == "sessions" || key.name == "asks" || key.name == "seeds"
	case FactSessionStateChanged, FactSessionRespawned, FactSessionPTYExited, FactSessionLiveChanged,
		FactPluginInstalled, FactPluginUninstalled, FactPluginConnected, FactPluginDisconnected, FactPluginHealthChanged, FactPluginDriverRegistered:
		return key.name == "sessions" || key.name == "asks"
	case FactSettingChanged:
		switch ev.Subject {
		case "":
			return key.name == "sessions" || key.name == "seeds" || key.name == "asks" || key.name == "app"
		case setting.WhatsNewDismissed.Key:
			return key.name == "app"
		case setting.GardenV2Enabled.Key:
			return key.name == "seeds" || key.name == "sessions" || key.name == "asks"
		case setting.GardenTenderResume.Key:
			return key.name == "asks" || key.name == "sessions"
		case setting.QueueModeEnabled.Key, setting.QueueShowHiddenSessions.Key, setting.QueueCrewEnabled.Key, setting.ActivityIntervals.Key:
			return key.name == "sessions"
		default:
			return false
		}
	}
	return false
}

func (d *Daemon) runDataSets(done <-chan struct{}) {
	sets := &d.dataSets
	timer := time.NewTimer(time.Hour)
	timer.Stop()
	for {
		select {
		case <-done:
			timer.Stop()
			return
		case <-sets.wake:
		case <-timer.C:
		}
		next := d.reshapeDataSets()
		timer.Stop()
		if !next.IsZero() {
			timer.Reset(time.Until(next))
		}
	}
}

// reshapeDataSets shapes every dirty or due wanted set again, tells the tiles
// when one changed, and says when the soonest wanted set next changes on its own.
func (d *Daemon) reshapeDataSets() time.Time {
	now := time.Now()
	sets := &d.dataSets
	sets.mu.Lock()
	byProfile := map[string][]string{}
	var stores []dataSetKey
	for key := range sets.wanted {
		held, has := sets.held[key]
		due := has && !held.next.IsZero() && !held.next.After(now)
		if !sets.dirty[key] && has && !due {
			continue
		}
		delete(sets.dirty, key)
		if key.view != "" {
			stores = append(stores, key)
			continue
		}
		byProfile[key.profileID] = append(byProfile[key.profileID], key.name)
	}
	rateLimitedUntil := sets.rateLimitedUntil
	sets.mu.Unlock()

	shaped := map[dataSetKey]heldDataSet{}
	for profileID, names := range byProfile {
		facts := d.dataSetFacts(profileID, names, rateLimitedUntil)
		for _, name := range names {
			values, next := shapeDataSet(name, facts, now)
			raw, err := json.Marshal(values)
			if err != nil {
				d.logf("data set %s of %s: %v", name, profileID, err)
				continue
			}
			shaped[dataSetKey{profileID: profileID, name: name}] = heldDataSet{values: raw, next: next}
		}
	}
	for _, key := range stores {
		shaped[key] = d.shapeViewStore(key)
	}

	sets.mu.Lock()
	changed := false
	for key, set := range shaped {
		if !sets.wanted[key] {
			continue
		}
		if was, held := sets.held[key]; held && bytes.Equal(was.values, set.values) && was.failure == set.failure {
			set.revision = was.revision
		} else {
			sets.revisions++
			set.revision = sets.revisions
			changed = true
		}
		sets.held[key] = set
	}
	var soonest time.Time
	for key := range sets.wanted {
		if set, held := sets.held[key]; held && !set.next.IsZero() && (soonest.IsZero() || set.next.Before(soonest)) {
			soonest = set.next
		}
	}
	sets.mu.Unlock()
	if changed {
		d.nudgeDesktopTileContent()
	}
	return soonest
}

// dataSetFacts reads only the slices needed by names as profileID sees them.
func (d *Daemon) dataSetFacts(profileID string, names []string, rateLimitedUntil string) *dataSetFacts {
	var needSessions, needDesktops, needSettings, needHarnesses, needOutposts, needCrew, needAsks, needSeeds, needPRs bool
	for _, name := range names {
		switch name {
		case "sessions":
			needSessions, needDesktops, needSettings, needHarnesses, needOutposts, needCrew, needAsks, needSeeds = true, true, true, true, true, true, true, true
		case "asks":
			needSessions, needHarnesses, needCrew, needAsks, needSeeds = true, true, true, true, true
		case "seeds":
			needSeeds = true
		case "pull-requests":
			needPRs = true
		case "app":
			needSettings = true
		}
	}
	facts := &dataSetFacts{
		profileID:        profileID,
		settings:         map[string]string{},
		rateLimitedUntil: rateLimitedUntil,
	}
	if needSessions {
		var profileSessions []*protocol.Session
		for _, s := range d.store.List("") {
			if s.ProfileID == profileID {
				profileSessions = append(profileSessions, s)
			}
		}
		facts.sessions = d.sessionsForBroadcast(profileSessions)
	}
	if needCrew {
		for _, member := range d.crewForBroadcast() {
			if member.ProfileID == profileID {
				facts.crew = append(facts.crew, member)
			}
		}
	}
	if needHarnesses {
		facts.harnesses = d.harnessCatalog()
	}
	if needOutposts {
		facts.outposts = d.outpostsUpdatedMessage().Outposts
	}
	if needAsks {
		facts.asks = d.asksSnapshot(profileID, d.asks()).Asks
	}
	if needSeeds {
		facts.seeds, facts.closedWaited = d.dataSetSeeds(profileID)
	}
	if needPRs {
		facts.prs = protocol.PRsToValues(d.store.ListPRs(""))
		facts.repos = protocol.RepoStatesToValues(d.store.ListRepoStates())
		facts.authors = protocol.AuthorStatesToValues(d.store.ListAuthorStates())
		facts.pollingOff = gitHubPollingOffReason()
	}
	if needSettings {
		for key, value := range d.settingsSnapshot(profileID) {
			if text, ok := value.(string); ok {
				facts.settings[key] = text
			}
		}
	}
	if needDesktops {
		if _, desktops, _, err := d.store.ProfileArrangementSeq(profileID); err != nil {
			d.logf("data sets: reading the desktops of %s: %v", profileID, err)
		} else if facts.desktops, err = d.protocolDesktops(desktops); err != nil {
			d.logf("data sets: the desktops of %s: %v", profileID, err)
		}
	}
	return facts
}

// viewSourceKeys is the data set each attn= and store= source of a view
// kept as kept reads, by the source's place in its sources. A store of its own
// has none while the view is not kept.
func viewSourceKeys(view *protocol.ViewDocument, kept keptViewKey, profileID string) map[int]dataSetKey {
	keys := map[int]dataSetKey{}
	if view == nil {
		return keys
	}
	for i, source := range view.Sources {
		switch source.Kind {
		case protocol.ViewSourceKindAttn:
			if slices.ContainsFunc(catalog.DataSets, func(set catalog.DataSet) bool { return set.Name == source.ID }) {
				keys[i] = dataSetKey{profileID: profileID, name: source.ID}
			}
		case protocol.ViewSourceKindStore:
			if store, err := storeOfSource(source.ID, kept, profileID); err == nil {
				keys[i] = dataSetKey{profileID: store.profileID, name: store.set, view: store.view}
			}
		}
	}
	return keys
}

// shapeViewStore reads the items of the store key names.
func (d *Daemon) shapeViewStore(key dataSetKey) heldDataSet {
	items, err := d.viewStoreItems(viewStore{profileID: key.profileID, view: key.view, set: key.name})
	if err != nil {
		var refused *command.Refusal
		if !errors.As(err, &refused) {
			d.logf("store %s of %s: %v", key.name, key.view, err)
		}
		return heldDataSet{failure: err.Error()}
	}
	raw, _ := json.Marshal(items)
	return heldDataSet{values: raw}
}

// withDataSets is view, kept as kept, with the values of its data sets and
// stores as profileID sees them, and the newest revision among them; false
// while one is not read yet.
func (d *Daemon) withDataSets(view *protocol.ViewDocument, kept keptViewKey, profileID string) (*protocol.ViewDocument, int, bool) {
	keys := viewSourceKeys(view, kept, profileID)
	if len(keys) == 0 && (view == nil || !ownsViewStore(view)) {
		return view, 0, true
	}
	sets := &d.dataSets
	sets.mu.Lock()
	held := make(map[int]heldDataSet, len(keys))
	for i, key := range keys {
		set, ok := sets.held[key]
		if !ok {
			sets.mu.Unlock()
			return nil, 0, false
		}
		held[i] = set
	}
	sets.mu.Unlock()
	filled, revision := applyDataSets(view, held)
	return filled, revision, true
}

// withLiveDataSets fills view's attn= and store= sources directly for
// one-shot reads such as view_read.
func (d *Daemon) withLiveDataSets(view *protocol.ViewDocument, kept keptViewKey, profileID string) *protocol.ViewDocument {
	keys := viewSourceKeys(view, kept, profileID)
	if len(keys) == 0 && (view == nil || !ownsViewStore(view)) {
		return view
	}
	d.dataSets.mu.Lock()
	rateLimitedUntil := d.dataSets.rateLimitedUntil
	d.dataSets.mu.Unlock()
	var names []string
	for _, key := range keys {
		if key.view == "" && !slices.Contains(names, key.name) {
			names = append(names, key.name)
		}
	}
	var facts *dataSetFacts
	if len(names) > 0 {
		facts = d.dataSetFacts(profileID, names, rateLimitedUntil)
	}
	now := time.Now()
	held := make(map[int]heldDataSet, len(keys))
	for i, key := range keys {
		if key.view != "" {
			held[i] = d.shapeViewStore(key)
			continue
		}
		values, _ := shapeDataSet(key.name, facts, now)
		raw, err := json.Marshal(values)
		if err != nil {
			d.logf("data set %s of %s: %v", key.name, profileID, err)
			held[i] = heldDataSet{failure: err.Error()}
			continue
		}
		held[i] = heldDataSet{values: raw}
	}
	filled, _ := applyDataSets(view, held)
	return filled
}

func applyDataSets(view *protocol.ViewDocument, held map[int]heldDataSet) (*protocol.ViewDocument, int) {
	filled := *view
	filled.Sources = slices.Clone(view.Sources)
	filled.Values = slices.Clone(view.Values)
	used, _ := json.Marshal(view.Values)
	budget := maxViewDataBytes - len(used)
	revision := 0
	for i := range filled.Sources {
		source := &filled.Sources[i]
		set, ok := held[i]
		switch {
		case source.Kind == protocol.ViewSourceKindStore && !ok:
			source.State, source.Notice = protocol.ViewSourceStateFailed, protocol.Ptr(errViewNotKept.Error())
			continue
		case !ok:
			continue
		}
		revision = max(revision, set.revision)
		if set.failure != "" {
			source.State, source.Notice = protocol.ViewSourceStateFailed, protocol.Ptr(set.failure)
			continue
		}
		if len(set.values) > budget {
			source.State, source.Notice = protocol.ViewSourceStateFailed, protocol.Ptr(fmt.Sprintf("%s holds more than the %d bytes a view's sources hold together", source.ID, maxViewDataBytes))
			continue
		}
		budget -= len(set.values)
		source.State, source.Notice = protocol.ViewSourceStateOk, nil
		if source.Kind == protocol.ViewSourceKindStore && source.As == nil {
			name := source.ID
			if _, setName, shared := strings.Cut(name, "/"); shared {
				name = setName
			}
			source.As = protocol.Ptr(name)
		}
		filled.Values = append(filled.Values, protocol.ViewValues{Source: source.ID, Kind: source.Kind, Values: set.values})
	}
	return &filled, revision
}
