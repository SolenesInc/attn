package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	seedEvents "github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const gardenSnapshotLimit = docstore.MaxLimit

func (d *Daemon) ensureGardenCollections() {
	if d.store == nil {
		return
	}
	redeclaredAny := false
	for _, schema := range []docstore.CollectionSchema{
		garden.SeedsSchema(),
		garden.SeedBodiesSchema(),
		garden.NotesSchema(),
		garden.BodyVersionsSchema(),
		garden.DispatchesSchema(),
		garden.BedsSchema(),
	} {
		redeclared, err := d.store.DefineDocumentCollection(schema, d.clock.Wall(), collectionRedeclaredFact(schema.Namespace, schema.Collection))
		if err != nil {
			d.logf("garden: declaring %s/%s: %v", schema.Namespace, schema.Collection, err)
			continue
		}
		if redeclared {
			redeclaredAny = true
		}
	}
	if redeclaredAny {
		d.announceCommitted()
	}
	d.home.dispatchSeedsMu.Lock()
	d.home.dispatchSeeds, d.home.dispatchersBySession, d.home.dispatchFromChief, d.home.dispatchProjectionRevs, d.home.dispatchSeedsLoaded = nil, nil, nil, nil, false
	d.home.dispatchSeedsMu.Unlock()
}

func (d *Daemon) seedsCollection() (*docstore.CollectionSchema, error) {
	if d.store == nil {
		return nil, errors.New("no database")
	}
	return d.collectionFor(garden.Namespace, garden.CollectionSeeds)
}

func (d *Daemon) plantSeed(schema docstore.CollectionSchema, seed garden.Seed, body string) (docstore.Document, error) {
	docs, err := d.plantSeeds(schema, []garden.Seed{seed}, []string{body})
	if err != nil {
		return docstore.Document{}, err
	}
	return docs[0], nil
}

func (d *Daemon) plantSeeds(schema docstore.CollectionSchema, seeds []garden.Seed, bodies []string) ([]docstore.Document, error) {
	var docs []docstore.Document
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		var plantErr error
		docs, plantErr = d.plantSeedsProtected(protection, schema, seeds, bodies)
		return plantErr
	})
	return docs, err
}

func (d *Daemon) plantSeedProtected(protection foregroundCleanupProtection, schema docstore.CollectionSchema, seed garden.Seed, body string) (docstore.Document, error) {
	docs, err := d.plantSeedsProtected(protection, schema, []garden.Seed{seed}, []string{body})
	if err != nil {
		return docstore.Document{}, err
	}
	return docs[0], nil
}

func (d *Daemon) plantSeedsProtected(_ foregroundCleanupProtection, schema docstore.CollectionSchema, seeds []garden.Seed, bodies []string) ([]docstore.Document, error) {
	bodySchema, err := d.seedBodiesCollection()
	if err != nil {
		return nil, err
	}
	commits := make([]store.DocumentCommit, len(seeds), 2*len(seeds))
	born := make([]string, len(seeds))
	var occurrences []seedEvents.Occurrence
	for i, seed := range seeds {
		var err error
		seed.ProfileID, err = d.seedBirthProfile(seed)
		if err != nil {
			return nil, err
		}
		seed = d.initializeSeedLifecycle(seed)
		seeds[i], born[i] = seed, seed.ID
		body, err := seed.Encode()
		if err != nil {
			return nil, err
		}
		bodyCommit, err := seedBodyCommit(*bodySchema, seed.ID, bodies[i], true)
		if err != nil {
			return nil, err
		}
		commits = append(commits, bodyCommit)
		expected := docstore.ExpectAbsent
		commits[i] = store.DocumentCommit{
			Write: store.DocumentWrite{Schema: schema, ID: seed.ID, Body: body, Expected: &expected},
			Fact:  documentChangedFact(garden.Namespace, garden.CollectionSeeds, seed.ID, false),
		}
		planted, err := d.seedPlantingOccurrences(seed)
		if err != nil {
			return nil, err
		}
		occurrences = append(occurrences, planted...)
	}
	planter, _ := d.sessionOfActor(seeds[0].Planter)
	log, err := d.seedChangeLog(seedChange{
		author: seeds[0].Planter,
		cause:  planter, born: born, events: plainSeedEvents(occurrences...),
	})
	if err != nil {
		return nil, err
	}
	commits = append(commits, log.commits...)
	written, eventSeqs, err := d.store.CommitDocumentWritesWithEvents(commits, log.events, d.gardenTime())
	if err != nil {
		return nil, err
	}
	d.announceGardenCommit(eventSeqs)

	docs := make([]docstore.Document, len(seeds))
	for i, seed := range seeds {
		d.queueConversationKeepIfReferenceMoved(garden.Seed{}, seed)
		doc, found, err := d.store.GetDocument(schema, seed.ID)
		if err != nil || !found {
			docs[i] = docstore.Document{ID: seed.ID, Body: commits[i].Write.Body, Rev: written[i].Rev}
			continue
		}
		docs[i] = *doc
	}
	return docs, nil
}

func (d *Daemon) seedPlantingOccurrences(seed garden.Seed) ([]seedEvents.Occurrence, error) {
	planter, _ := d.sessionOfActor(seed.Planter)
	occurrences := make([]seedEvents.Occurrence, 0, len(seed.Edges)+2)
	planted, err := seedEvents.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().Planted, seed.ID, seedEvents.CausePayload{
		CausedBySessionID: planter, CausedBy: seed.Planter.String(),
	})
	if err != nil {
		return nil, err
	}
	occurrences = append(occurrences, planted)
	if seed.Status == garden.StatusGrowing {
		tender, _ := d.liveSessionOf(seed.Tender)
		tended, err := gardenSeedLifecycleOccurrence(garden.VerbTend, seed.ID, seedCause{session: planter, by: seed.Planter, notifiedSession: tender, directlyNotified: seed.Tender})
		if err != nil {
			return nil, err
		}
		occurrences = append(occurrences, tended)
	}
	for _, edge := range seed.Edges {
		linked, err := seedEvents.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().EdgeLinked, seed.ID, seedEvents.EdgePayload{
			EdgeKind: edge.Kind, TargetSeedID: edge.To, CausedBySessionID: planter, CausedBy: seed.Planter.String(),
		})
		if err != nil {
			return nil, err
		}
		occurrences = append(occurrences, linked)
	}
	return occurrences, nil
}

func (d *Daemon) readSeed(id string) (garden.Seed, docstore.Document, error) {
	id = strings.TrimSpace(id)
	if err := garden.ValidateID(id); err != nil {
		return garden.Seed{}, docstore.Document{}, err
	}
	schema, err := d.seedsCollection()
	if err != nil {
		return garden.Seed{}, docstore.Document{}, err
	}
	doc, found, err := d.store.GetDocument(*schema, id)
	if err != nil {
		return garden.Seed{}, docstore.Document{}, err
	}
	if !found {
		return garden.Seed{}, docstore.Document{}, protocol.Refuse(protocol.RefusalNotFound, "no seed %s is planted here; `{attn seed ls}` lists the garden", id)
	}
	seed, err := garden.Decode(doc.Body)
	if err != nil {
		return garden.Seed{}, docstore.Document{}, err
	}
	return seed, *doc, nil
}

type gardenRead struct {
	daemon  *Daemon
	parties parties
	seeds   []garden.Seed
	docs    map[string]docstore.Document
	beds    map[string]garden.Bed
	ready   map[string]bool
	plots   garden.PlotTree
	watches map[string][]store.WatchedPullRequest
}

type gardenSeeds struct {
	seeds      []garden.Seed
	docs       map[string]docstore.Document
	plots      garden.PlotTree
	unreadable map[string]error
}

func (s gardenSeeds) firstUnreadable() error {
	if len(s.unreadable) == 0 {
		return nil
	}
	return s.unreadable[slices.Min(slices.Collect(maps.Keys(s.unreadable)))]
}

func (d *Daemon) rememberedGardenSeeds() (gardenSeeds, error) {
	schema, err := d.seedsCollection()
	if err != nil {
		return gardenSeeds{}, err
	}
	return store.RememberDocuments(d.store, &d.home.gardenSeeds, *schema, func() (gardenSeeds, error) { return d.readGardenSeeds(*schema) }, func(previous gardenSeeds, written []string) (gardenSeeds, error) {
		return d.refreshGardenSeeds(*schema, previous, written)
	})
}

func (d *Daemon) readGarden(profileID ...string) (gardenRead, error) {
	all, err := d.rememberedGardenSeeds()
	if err != nil {
		return gardenRead{}, err
	}
	parties, err := d.readParties()
	if err != nil {
		return gardenRead{}, err
	}
	var watches map[string][]store.WatchedPullRequest
	if parties.anyOpenWait() {
		if watches, err = d.store.PullRequestWatchesToWaitingSeeds(); err != nil {
			return gardenRead{}, err
		}
	}
	profile := firstProfile(profileID)
	var bedsByID map[string]garden.Bed
	if d.on(setting.GardenV2Enabled) {
		var bedErr error
		_, _, bedsByID, bedErr = d.bedsInProfile(profile)
		if bedErr != nil {
			return gardenRead{}, bedErr
		}
	}
	seeds := all.inProfile(profile)
	out := gardenRead{daemon: d, parties: parties, seeds: seeds.seeds, docs: seeds.docs, beds: bedsByID, plots: seeds.plots, ready: map[string]bool{}, watches: watches}
	for _, seed := range garden.Ready(out.seeds, parties.claimHolds) {
		out.ready[seed.ID] = true
	}
	return out, nil
}

func (d *Daemon) readGardenSeeds(schema docstore.CollectionSchema) (gardenSeeds, error) {
	pausepoint.At(pausepoint.GardenSeedsReading)
	docs, err := d.store.ReadAllDocuments(schema)
	if err != nil {
		return gardenSeeds{}, err
	}
	out := gardenSeeds{docs: make(map[string]docstore.Document, len(docs)), seeds: make([]garden.Seed, 0, len(docs)), unreadable: map[string]error{}}
	for _, doc := range docs {
		seed, err := garden.Decode(doc.Body)
		if err != nil {
			d.logf("garden: seed %s has an unreadable body: %v", doc.ID, err)
			out.unreadable[doc.ID] = err
			continue
		}
		out.seeds = append(out.seeds, seed)
		out.docs[seed.ID] = doc
	}
	out.sortNewestFirst()
	out.plots = garden.NewPlotTree(out.seeds)
	return out, nil
}

func (s gardenSeeds) sortNewestFirst() {
	slices.SortFunc(s.seeds, func(a, b garden.Seed) int {
		if c := s.docs[b.ID].CreatedAt.Compare(s.docs[a.ID].CreatedAt); c != 0 {
			return c
		}
		return strings.Compare(b.ID, a.ID)
	})
}

func (d *Daemon) refreshGardenSeeds(schema docstore.CollectionSchema, previous gardenSeeds, written []string) (gardenSeeds, error) {
	out := gardenSeeds{docs: maps.Clone(previous.docs), unreadable: maps.Clone(previous.unreadable)}
	changed := map[string]bool{}
	var fresh []garden.Seed
	for _, id := range written {
		if changed[id] {
			continue
		}
		changed[id] = true
		delete(out.docs, id)
		delete(out.unreadable, id)
		doc, found, err := d.store.GetDocument(schema, id)
		if err != nil {
			return gardenSeeds{}, err
		}
		if !found {
			continue
		}
		seed, err := garden.Decode(doc.Body)
		if err != nil {
			d.logf("garden: seed %s has an unreadable body: %v", doc.ID, err)
			out.unreadable[doc.ID] = err
			continue
		}
		fresh = append(fresh, seed)
		out.docs[seed.ID] = *doc
	}
	out.seeds = make([]garden.Seed, 0, len(previous.seeds)+len(fresh))
	for _, seed := range previous.seeds {
		if !changed[seed.ID] {
			out.seeds = append(out.seeds, seed)
		}
	}
	out.seeds = append(out.seeds, fresh...)
	out.sortNewestFirst()
	out.plots = garden.NewPlotTree(out.seeds)
	return out, nil
}

func (s gardenSeeds) inProfile(profileID string) gardenSeeds {
	if profileID == "" {
		return s
	}
	seeds := make([]garden.Seed, 0, len(s.seeds))
	for _, seed := range s.seeds {
		if seed.ProfileID == profileID {
			seeds = append(seeds, seed)
		}
	}
	if len(seeds) == len(s.seeds) {
		return s
	}
	docs := make(map[string]docstore.Document, len(seeds))
	for _, seed := range seeds {
		docs[seed.ID] = s.docs[seed.ID]
	}
	return gardenSeeds{seeds: seeds, docs: docs, plots: garden.NewPlotTree(seeds)}
}

func (g gardenRead) wire(seeds []garden.Seed) []protocol.Seed {
	return g.daemon.withSeedBodies(g.wireWithoutBodies(seeds))
}

func (g gardenRead) wireWithoutBodies(seeds []garden.Seed) []protocol.Seed {
	out := make([]protocol.Seed, 0, len(seeds))
	for _, seed := range seeds {
		out = append(out, g.seedWithoutBody(seed, g.docs[seed.ID]))
	}
	return out
}

func (g gardenRead) rows(seeds []garden.Seed) []protocol.SeedRow {
	out := make([]protocol.SeedRow, 0, len(seeds))
	for _, seed := range seeds {
		out = append(out, g.row(seed, g.docs[seed.ID]))
	}
	return out
}

func (g gardenRead) effectiveBed(seed garden.Seed) (string, string) {
	if len(g.beds) == 0 {
		return "", ""
	}
	effID := garden.EffectiveBedID(seed, g.plots)
	if effID == "" {
		return "", ""
	}
	if bed, ok := g.beds[effID]; ok {
		return bed.ID, bed.Name
	}
	return "", ""
}

func (g gardenRead) rootBed(root garden.Seed) (string, string) {
	if len(g.beds) == 0 || root.BedID == "" {
		return "", ""
	}
	if bed, ok := g.beds[root.BedID]; ok {
		return bed.ID, bed.Name
	}
	return "", ""
}

func (g gardenRead) row(seed garden.Seed, doc docstore.Document) protocol.SeedRow {
	row := protocol.SeedRow{
		ProfileID:    seed.ProfileID,
		ID:           seed.ID,
		Title:        seed.Title,
		Status:       seed.Status,
		StepSlug:     seed.StepSlug,
		Claimed:      g.parties.claimHolds(seed),
		Ready:        g.ready[seed.ID],
		Edges:        make([]protocol.SeedEdge, 0, len(seed.Edges)),
		PlotProgress: g.progress(seed.ID),
		CheckTally:   checkTallyToProtocol(g.plots.EffectiveCheckTally(seed.ID)),
		HarvestWhen:  harvestConditionView(g.parties, seed.HarvestWhen),
		Wait:         g.waitView(seed),
		CreatedAt:    doc.CreatedAt.UTC().Format(time.RFC3339),
		UpdatedAt:    doc.UpdatedAt.UTC().Format(time.RFC3339),
	}
	if !seed.Tender.IsZero() {
		row.Tender = protocol.Ptr(g.parties.view(seed.Tender))
	}
	if seed.AutomationID > 0 {
		row.AutomationID = protocol.Ptr(seed.AutomationID)
	}
	if bedID, bedName := g.effectiveBed(seed); bedID != "" {
		row.BedID = protocol.Ptr(bedID)
		row.Bed = protocol.Ptr(bedName)
	}
	if seed.Pulse != "" && g.daemon != nil && g.daemon.on(setting.GardenV2Enabled) {
		row.Pulse = protocol.Ptr(seed.Pulse)
		if seed.PulseAt != "" {
			row.PulseAt = protocol.Ptr(seed.PulseAt)
		}
	}
	for _, e := range seed.Edges {
		row.Edges = append(row.Edges, protocol.SeedEdge{Kind: e.Kind, To: e.To})
	}
	return row
}

func (g gardenRead) seed(seed garden.Seed, doc docstore.Document) protocol.Seed {
	wire := g.seedWithoutBody(seed, doc)
	return g.daemon.withSeedBodies([]protocol.Seed{wire})[0]
}

func (g gardenRead) seedWithoutBody(seed garden.Seed, doc docstore.Document) protocol.Seed {
	wire := g.seedToProtocol(seed, doc)
	wire.PlotProgress = g.progress(seed.ID)
	if wire.PlotProgress != nil {
		closed := 0
		for _, child := range g.plots.Children(seed.ID) {
			if g.plots.IsHiddenClosed(child) {
				closed++
			}
		}
		wire.HiddenClosedChildren = protocol.Ptr(closed)
	}
	wire.Checks = g.checks(seed.ID)
	wire.SharedChecks = g.sharedChecks(seed.ID)
	return wire
}

func (g gardenRead) progress(id string) *protocol.SeedPlotProgress {
	p := g.plots.Progress(id, g.ready)
	if p.Total == 0 {
		return nil
	}
	return &protocol.SeedPlotProgress{
		Total:    p.Total,
		Done:     p.Done,
		Withered: p.Withered,
		Growing:  p.Growing,
		Parked:   p.Parked,
		Ready:    p.Ready,
		Blocked:  p.Blocked,
		Checks:   checkTallyToProtocol(p.Checks),
	}
}

func (d *Daemon) seedWire(seed garden.Seed, doc docstore.Document) protocol.Seed {
	return d.readGardenAround(seed).seed(seed, doc)
}

func (d *Daemon) readGardenAround(seed garden.Seed) gardenRead {
	read, err := d.readGarden(seed.ProfileID)
	if err != nil {
		d.logf("garden: reading the garden around %s: %v", seed.ID, err)
		read.daemon = d
	}
	return read
}

func (g gardenRead) seedToProtocol(seed garden.Seed, doc docstore.Document) protocol.Seed {
	stateChangedAt := strings.TrimSpace(seed.StateChangedAt)
	stateChangedAtExact := stateChangedAt != ""
	if stateChangedAt == "" {
		stateChangedAt = doc.UpdatedAt.UTC().Format(time.RFC3339Nano)
	}
	out := protocol.Seed{
		ID:                  seed.ID,
		ProfileID:           seed.ProfileID,
		Title:               seed.Title,
		Status:              seed.Status,
		StepSlug:            seed.StepSlug,
		Planter:             g.parties.actor(seed.Planter),
		Claimed:             g.parties.claimHolds(seed),
		LastExecutionID:     protocol.Ptr(protocol.TrimID(seed.LastExecutionID)),
		StateChangedAt:      stateChangedAt,
		StateChangedAtExact: stateChangedAtExact,
		Edges:               make([]protocol.SeedEdge, 0, len(seed.Edges)),
		Template:            seed.Template,
		Gate:                seed.Gate,
		Ready:               g.ready[seed.ID],
		Vars:                make([]protocol.SeedVar, 0, len(seed.Vars)),
		Rev:                 int(doc.Rev),
		CreatedAt:           doc.CreatedAt.UTC().Format(time.RFC3339),
		UpdatedAt:           doc.UpdatedAt.UTC().Format(time.RFC3339),
	}
	if protocol.TrimID(seed.LastExecutionID) == "" {
		out.LastExecutionID = nil
	}
	if seed.AutomationID > 0 {
		out.AutomationID = protocol.Ptr(seed.AutomationID)
	}
	if bedID, bedName := g.effectiveBed(seed); bedID != "" {
		out.BedID = protocol.Ptr(bedID)
		out.Bed = protocol.Ptr(bedName)
	}
	if seed.Pulse != "" && g.daemon != nil && g.daemon.on(setting.GardenV2Enabled) {
		out.Pulse = protocol.Ptr(seed.Pulse)
		if seed.PulseAt != "" {
			out.PulseAt = protocol.Ptr(seed.PulseAt)
		}
	}
	if !seed.Tender.IsZero() {
		out.Tender = protocol.Ptr(g.parties.view(seed.Tender))
	}
	if seed.Reason != "" {
		out.Reason = protocol.Ptr(seed.Reason)
	}
	out.HarvestWhen = harvestConditionView(g.parties, seed.HarvestWhen)
	out.Wait = g.waitView(seed)
	out.Authorization = g.daemon.seedAuthorizationView(g.parties, seed.Authorization)
	for _, e := range seed.Edges {
		out.Edges = append(out.Edges, protocol.SeedEdge{Kind: e.Kind, To: e.To})
	}
	for _, v := range seed.Vars {
		wire := protocol.SeedVar{Name: v.Name}
		if v.Description != "" {
			wire.Description = protocol.Ptr(v.Description)
		}
		if v.Required {
			wire.Required = protocol.Ptr(true)
		}
		if v.Default != "" {
			wire.Default = protocol.Ptr(v.Default)
		}
		if v.Pattern != "" {
			wire.Pattern = protocol.Ptr(v.Pattern)
		}
		if len(v.Enum) > 0 {
			wire.Enum = v.Enum
		}
		out.Vars = append(out.Vars, wire)
	}
	return out
}

func harvestConditionView(parties parties, condition *garden.HarvestCondition) *protocol.SeedHarvestCondition {
	if condition == nil {
		return nil
	}
	return &protocol.SeedHarvestCondition{
		PullRequest: condition.PullRequest,
		URL:         condition.URL,
		SetAt:       condition.SetAt,
		Reason:      protocol.Ptr(condition.Reason),
		SetBy:       parties.actor(condition.SetBy),
	}
}

func (d *Daemon) seedDetailsWire(read gardenRead, seed garden.Seed, doc docstore.Document) protocol.Seed {
	wire := read.seed(seed, doc)
	d.decorateSeedHarvestCheck(&wire)
	d.decorateSeedContinuation(&wire, seed)
	return wire
}

func (d *Daemon) pinnedGardenSeeds(read gardenRead) map[string]bool {
	var pinned map[string]bool
	for sessionID, seedID := range d.gardenDispatchSeedsBySession() {
		if seedID == "" || !read.parties.sessions[sessionID].open {
			continue
		}
		if _, exists := read.plots.Seed(seedID); !exists {
			continue
		}
		if pinned == nil {
			pinned = map[string]bool{}
		}
		pinned[seedID] = true
	}
	return pinned
}

func (d *Daemon) seedsForBroadcast(profileID ...string) (seeds []protocol.Seed, total int, closedCounts *protocol.GardenClosedCounts) {
	if d.store == nil {
		return nil, 0, nil
	}
	read, err := d.readGarden(profileID...)
	if err != nil {
		if !docstore.IsUndeclaredCollection(err) {
			d.logf("garden: reading seeds for broadcast: %v", err)
		}
		return nil, 0, nil
	}
	return read.wireWithoutBodies(d.liveSeeds(read)), len(read.seeds), gardenClosedCounts(read)
}

func (d *Daemon) liveSeeds(read gardenRead) []garden.Seed {
	return garden.LiveWindow(read.seeds, read.plots, d.pinnedGardenSeeds(read))
}

func (d *Daemon) moduleSeeds(profileID string) []protocol.Seed {
	if d.store == nil {
		return nil
	}
	read, err := d.readGarden(profileID)
	if err != nil {
		if !docstore.IsUndeclaredCollection(err) {
			d.logf("garden: reading seeds for modules: %v", err)
		}
		return nil
	}
	return read.wireWithoutBodies(d.liveSeeds(read))
}

func (d *Daemon) projectGardenSeeds() {
	if d.store == nil {
		return
	}
	d.projectSnapshot(snapshotGarden, func() {
		windows := map[string]gardenWindow{}
		d.wsHub.ForEachClient(func(client *wsClient) {
			profileID := client.selectedProfile()
			window, ok := windows[profileID]
			if !ok {
				window = d.gardenWindow(profileID)
				windows[profileID] = window
			}
			d.sendGardenChanges(client, window)
		})
	})
}

func (d *Daemon) projectGardenUnchanged() {
	if d.store == nil || d.wsHub == nil {
		return
	}
	d.projectSnapshotUnlessPending(snapshotGarden, func() {
		d.wsHub.ForEachClient(d.sendGardenUnchanged)
	})
}

func (d *Daemon) sendGardenError(conn net.Conn, verb string, err error) {
	failure := gardenFailure(verb, err)
	d.sendRefusal(conn, failure.Error(), failure)
}

func gardenFailure(verb string, err error) error {
	return fmt.Errorf("seed %s: %w", verb, err)
}

func (d *Daemon) seedPlant(ctx context.Context, msg *seedPlantRequest, by who.Actor) (*protocol.SeedPlantResult, error) {
	seed, read, err := d.plantSeedRequest(ctx, msg, by)
	if err != nil {
		return nil, gardenFailure("plant", err)
	}
	hits, err := d.similarSeeds(read, []string{msg.Title}, []string{seed.ID, strings.TrimSpace(protocol.Deref(msg.PartOf))})
	if err != nil {
		d.logf("garden: similar seeds after planting %s: %v", seed.ID, err)
	}
	result, err := widen[protocol.SeedPlantResult](seed)
	if err != nil {
		return nil, err
	}
	result.Similar = similarWire(read, hits, []string{seed.ID})
	return &result, nil
}

func widen[Result any](part any) (Result, error) {
	var result Result
	data, err := json.Marshal(part)
	if err != nil {
		return result, err
	}
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&result); err != nil {
		return result, fmt.Errorf("%T does not hold every field of %T: %w", result, part, err)
	}
	return result, nil
}

func (d *Daemon) plantSeedRequest(ctx context.Context, msg *seedPlantRequest, by who.Actor) (protocol.Seed, gardenRead, error) {
	title := strings.TrimSpace(msg.Title)
	body := protocol.Deref(msg.Body)
	if err := garden.ValidatePlant(title, body); err != nil {
		return protocol.Seed{}, gardenRead{}, err
	}
	checks := checkDefinitionsFromProtocol(msg.Checks)
	schema, err := d.seedsCollection()
	if err != nil {
		return protocol.Seed{}, gardenRead{}, err
	}

	seed := garden.Seed{
		ProfileID: protocol.Deref(msg.ProfileID),
		Title:     title,
		Status:    garden.StatusPlanted,
		StepSlug:  garden.StepSlug(title),
		Planter:   by,
		Edges:     []garden.Edge{},
		Vars:      []garden.Var{},
	}
	plot := strings.TrimSpace(protocol.Deref(msg.PartOf))
	if plot != "" {
		if _, _, err := d.readSeed(plot); err != nil {
			return protocol.Seed{}, gardenRead{}, err
		}
		seed.Edges = append(seed.Edges, garden.Edge{Kind: garden.EdgePartOf, To: plot})
	}
	bedID, err := d.resolveBedForPlanting(ctx, seed.ProfileID, protocol.Deref(msg.Bed), plot, protocol.Deref(msg.SourceSessionID), protocol.Deref(msg.CallerDirectory))
	if err != nil {
		return protocol.Seed{}, gardenRead{}, err
	}
	seed.BedID = bedID
	if plot != "" && len(checks) > 0 {
		d.home.checkIDsMu.Lock()
		defer d.home.checkIDsMu.Unlock()
		read, err := d.readGarden(protocol.Deref(msg.ProfileID))
		if err != nil {
			return protocol.Seed{}, gardenRead{}, err
		}
		if err := read.plots.RefuseUsedCheckIDs(plot, checks); err != nil {
			return protocol.Seed{}, gardenRead{}, err
		}
		seed.Checks = read.plots.NumberChecks(plot, checks)
	} else {
		seed.Checks = garden.PlotTree{}.NumberChecks("", checks)
	}
	if err := garden.ValidateCheckDefinitions(seed.Checks); err != nil {
		return protocol.Seed{}, gardenRead{}, err
	}
	if origin := strings.TrimSpace(protocol.Deref(msg.DiscoveredFrom)); origin != "" {
		if _, _, err := d.readSeed(origin); err != nil {
			return protocol.Seed{}, gardenRead{}, err
		}
		seed.Edges = append(seed.Edges, garden.Edge{Kind: garden.EdgeDiscoveredFrom, To: origin})
	}
	seed, doc, err := d.mintAndPlant(*schema, seed, body)
	if err != nil {
		return protocol.Seed{}, gardenRead{}, err
	}
	read := d.readGardenAround(seed)
	return read.seed(seed, doc), read, nil
}

func (d *Daemon) seedPlot(ctx context.Context, msg *seedPlotRequest, by who.Actor) (*protocol.SeedPlotResult, error) {
	spec := garden.PlotSpec{
		Title: strings.TrimSpace(msg.Title), Body: protocol.Deref(msg.Body), Checks: checkDefinitionsFromProtocol(msg.Checks),
		PartOf: protocol.Deref(msg.PartOf), DiscoveredFrom: protocol.Deref(msg.DiscoveredFrom), Bed: strings.TrimSpace(protocol.Deref(msg.Bed)),
	}
	for _, child := range msg.Children {
		spec.Children = append(spec.Children, garden.PlotChildSpec{
			Title:  strings.TrimSpace(child.Title),
			Body:   protocol.Deref(child.Body),
			Checks: checkDefinitionsFromProtocol(child.Checks),
			After:  child.After,
		})
	}
	if err := garden.ValidatePlotSpec(spec); err != nil {
		return nil, gardenFailure("plot", err)
	}
	bedID, err := d.resolveBedForPlanting(ctx, protocol.Deref(msg.ProfileID), spec.Bed, spec.PartOf, protocol.Deref(msg.SourceSessionID), protocol.Deref(msg.CallerDirectory))
	if err != nil {
		return nil, gardenFailure("plot", err)
	}
	checks := slices.Clone(spec.Checks)
	for _, child := range spec.Children {
		checks = append(checks, child.Checks...)
	}
	if spec.PartOf != "" && len(checks) > 0 {
		d.home.checkIDsMu.Lock()
		defer d.home.checkIDsMu.Unlock()
		read, err := d.readGarden(protocol.Deref(msg.ProfileID))
		if err != nil {
			return nil, gardenFailure("plot", err)
		}
		if checkID, owner, used := read.plots.UsedCheckID(spec.PartOf, checks); used {
			return nil, gardenFailure("plot", protocol.Refuse(protocol.RefusalConflict,
				"%s is already used by %s in the plot this payload joins, and one id names one statement in a plot tree; number the payload's checks from %s up",
				checkID, owner, read.plots.NextCheckID(spec.PartOf)))
		}
	}
	schema, err := d.seedsCollection()
	if err != nil {
		return nil, gardenFailure("plot", err)
	}
	seeds, bodies, err := d.plotSeeds(*schema, spec, protocol.Deref(msg.ProfileID), by)
	if err != nil {
		return nil, gardenFailure("plot", err)
	}
	if bedID != "" && len(seeds) > 0 {
		seeds[0].BedID = bedID
	}

	var result protocol.SeedPlotResult
	var plotErr error
	d.coalesceSnapshots(func() {
		docs, err := d.plantSeeds(*schema, seeds, bodies)
		if err != nil {
			plotErr = err
			return
		}
		planted := make([]string, len(seeds))
		titles := make([]string, len(seeds))
		for i, seed := range seeds {
			planted[i], titles[i] = seed.ID, seed.Title
		}
		read := d.readGardenAround(seeds[0])
		hits, err := d.similarSeeds(read, titles, append(slices.Clone(planted), spec.PartOf))
		if err != nil {
			d.logf("garden: similar seeds after planting plot %s: %v", seeds[0].ID, err)
		}
		result.Similar = similarWire(read, hits, planted)
		result.Crown = read.seed(seeds[0], docs[0])
		for i := 1; i < len(seeds); i++ {
			result.Children = append(result.Children, read.seed(seeds[i], docs[i]))
		}
	})
	if plotErr != nil {
		return nil, gardenFailure("plot", plotErr)
	}
	return &result, nil
}

func (d *Daemon) plotSeeds(schema docstore.CollectionSchema, spec garden.PlotSpec, profileID string, planter who.Actor) ([]garden.Seed, []string, error) {
	seeds := make([]garden.Seed, 1+len(spec.Children))
	bodies := make([]string, len(seeds))
	ids, err := d.mintSeedIDsInPlantingOrder(schema, len(seeds))
	if err != nil {
		return nil, nil, err
	}
	bySlug := make(map[string]*garden.Seed, len(spec.Children))
	for i, id := range ids {
		title, body, checks := spec.Title, spec.Body, spec.Checks
		if i > 0 {
			child := spec.Children[i-1]
			title, body, checks = child.Title, child.Body, child.Checks
		}
		bodies[i] = body
		seeds[i] = garden.Seed{
			ID: id, ProfileID: profileID, Title: title, Status: garden.StatusPlanted,
			StepSlug: garden.StepSlug(title), Planter: planter,
			Edges: []garden.Edge{}, Vars: []garden.Var{}, Checks: checks,
		}
		if i > 0 {
			seeds[i].Edges = append(seeds[i].Edges, garden.Edge{Kind: garden.EdgePartOf, To: seeds[0].ID})
			bySlug[seeds[i].StepSlug] = &seeds[i]
		}
	}
	if spec.PartOf != "" {
		seeds[0].Edges = append(seeds[0].Edges, garden.Edge{Kind: garden.EdgePartOf, To: spec.PartOf})
	}
	if spec.DiscoveredFrom != "" {
		seeds[0].Edges = append(seeds[0].Edges, garden.Edge{Kind: garden.EdgeDiscoveredFrom, To: spec.DiscoveredFrom})
	}
	for i, child := range spec.Children {
		for _, sibling := range child.After {
			first := bySlug[garden.StepSlug(strings.TrimSpace(sibling))]
			first.Edges = append(first.Edges, garden.Edge{Kind: garden.EdgeBlocks, To: seeds[i+1].ID})
		}
	}
	return seeds, bodies, nil
}

func (d *Daemon) similarSeeds(read gardenRead, titles, excluded []string) ([]garden.SimilarHit, error) {
	rows := make([][]docstore.TextMatch, len(titles))
	for i, title := range titles {
		var err error
		rows[i], err = d.matchSeedText(docstore.Words(title))
		if err != nil {
			return nil, err
		}
	}
	return garden.Similar(rows, read.seeds, excluded), nil
}

func similarWire(read gardenRead, hits []garden.SimilarHit, planted []string) []protocol.SeedSimilar {
	out := make([]protocol.SeedSimilar, 0, len(hits))
	for _, hit := range hits {
		out = append(out, protocol.SeedSimilar{
			Seed:       read.row(hit.Seed, read.docs[hit.Seed.ID]),
			LastActive: hit.LastActive.UTC().Format(docstore.TimeFormat),
			Like:       planted[hit.TitleIndex],
		})
	}
	return out
}

func (d *Daemon) mintAndPlant(schema docstore.CollectionSchema, seed garden.Seed, body string) (garden.Seed, docstore.Document, error) {
	var planted garden.Seed
	var doc docstore.Document
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		var plantErr error
		planted, doc, plantErr = d.mintAndPlantProtected(protection, schema, seed, body)
		return plantErr
	})
	return planted, doc, err
}

func (d *Daemon) mintAndPlantProtected(protection foregroundCleanupProtection, schema docstore.CollectionSchema, seed garden.Seed, body string) (garden.Seed, docstore.Document, error) {
	var profileErr error
	seed.ProfileID, profileErr = d.seedBirthProfile(seed)
	if profileErr != nil {
		return seed, docstore.Document{}, profileErr
	}
	seed = d.initializeSeedLifecycle(seed)
	const mintAttempts = 3
	var lastErr error
	for range mintAttempts {
		id, err := d.mintSeedID()
		if err != nil {
			return seed, docstore.Document{}, err
		}
		seed.ID = id
		doc, err := d.plantSeedProtected(protection, schema, seed, body)
		if err == nil {
			return seed, doc, nil
		}
		if !docstore.IsConflict(err) {
			return seed, docstore.Document{}, err
		}
		lastErr = err
	}
	return seed, docstore.Document{}, fmt.Errorf(
		"minted %d seed ids and every one was already planted, which a working random source does not do: %w",
		mintAttempts, lastErr)
}

func (d *Daemon) mintSeedID() (string, error) {
	return garden.NewID()
}

func (d *Daemon) mintSeedIDsInPlantingOrder(schema docstore.CollectionSchema, n int) ([]string, error) {
	ids := make([]string, n)
	for i := range ids {
		id, err := d.mintUnplantedSeedID(schema)
		if err != nil {
			return nil, err
		}
		ids[i] = id
	}
	slices.Sort(ids)
	return ids, nil
}

func (d *Daemon) mintUnplantedSeedID(schema docstore.CollectionSchema) (string, error) {
	const mintAttempts = 3
	for range mintAttempts {
		id, err := d.mintSeedID()
		if err != nil {
			return "", err
		}
		_, found, err := d.store.GetDocument(schema, id)
		if err != nil {
			return "", err
		}
		if !found {
			return id, nil
		}
	}
	return "", fmt.Errorf("minted %d seed ids and every one was already planted, which a working random source does not do", mintAttempts)
}

func (d *Daemon) seedList(msg *seedListRequest) (*protocol.SeedListResult, error) {
	read, err := d.readGarden(protocol.Deref(msg.ProfileID))
	if err != nil {
		return nil, gardenFailure("ls", err)
	}
	result := &protocol.SeedListResult{Total: len(read.seeds)}
	seeds := read.seeds
	if plotID := strings.TrimSpace(protocol.Deref(msg.Plot)); plotID != "" {
		if protocol.Deref(msg.Stale) {
			return nil, gardenFailure("ls", protocol.Refuse(protocol.RefusalInvalidInput, "--plot lists every child of the plot and --stale narrows the whole garden; pass one of them"))
		}
		plot, _, err := d.readSeed(plotID)
		if err != nil {
			return nil, gardenFailure("ls", err)
		}
		seeds = plotChildren(read, plot.ID)
		result.Total = len(seeds)
	}
	if protocol.Deref(msg.Stale) {
		window := garden.DefaultStaleWindow
		if s := protocol.Deref(msg.StaleWindowSeconds); s > 0 {
			window = time.Duration(s) * time.Second
		}
		seeds, err = d.staleSeeds(read, window)
		if err != nil {
			return nil, gardenFailure("ls", err)
		}
		result.Total = len(seeds)
		result.StaleWindowSeconds = protocol.Ptr(int(window / time.Second))
	}
	if protocol.Deref(msg.Waiting) {
		seeds = read.waiting(seeds)
		result.Total = len(seeds)
	}
	if bedFilter := strings.TrimSpace(protocol.Deref(msg.Bed)); bedFilter != "" {
		if !d.on(setting.GardenV2Enabled) {
			return nil, gardenFailure("ls", gardenV2OffRefusal())
		}
		targetBedID := ""
		if !strings.EqualFold(bedFilter, "unassigned") {
			bed, err := d.resolveBedInProfile(protocol.Deref(msg.ProfileID), bedFilter)
			if err != nil {
				return nil, gardenFailure("ls", err)
			}
			targetBedID = bed.ID
		}
		filtered := make([]garden.Seed, 0, len(seeds))
		for _, seed := range seeds {
			effID, _ := read.effectiveBed(seed)
			if effID == targetBedID {
				filtered = append(filtered, seed)
			}
		}
		seeds = filtered
		result.Total = len(seeds)
	}
	result.Seeds = read.rows(garden.Window(seeds, gardenSnapshotLimit))
	return result, nil
}

func (d *Daemon) staleSeeds(read gardenRead, window time.Duration) ([]garden.Seed, error) {
	now := d.clock.Wall()
	lastMoved := make(map[string]time.Time, len(read.seeds))
	for _, seed := range read.seeds {
		if garden.Closed(seed.Status) {
			continue
		}
		moved := read.docs[seed.ID].UpdatedAt
		if now.Sub(moved) >= window {
			note, err := d.newestNoteAt(seed.ID)
			if err != nil {
				return nil, err
			}
			if note.After(moved) {
				moved = note
			}
		}
		lastMoved[seed.ID] = moved
	}
	return garden.Stale(read.seeds, lastMoved, window, now), nil
}

func (d *Daemon) newestNoteAt(seedID string) (time.Time, error) {
	readNotes, _, err := d.runDocQuery(docstore.Query{
		Namespace:  garden.Namespace,
		Collection: garden.CollectionNotes,
		Filters:    []docstore.Filter{{Field: "seed", Op: docstore.OpEq, Value: seedID}},
		Sort:       &docstore.Sort{Field: docstore.FieldCreatedAt, Desc: true},
		Limit:      1,
	})
	if err != nil {
		return time.Time{}, err
	}
	if len(readNotes.Documents) == 0 {
		return time.Time{}, nil
	}
	return readNotes.Documents[0].CreatedAt, nil
}

func (d *Daemon) seedShow(ctx context.Context, msg *seedShowRequest) (*protocol.SeedShowResult, error) {
	mark, err := d.takeGardenBookmark()
	if err != nil {
		return nil, gardenFailure("show", err)
	}
	seed, doc, err := d.readSeed(msg.SeedID)
	if err != nil {
		return nil, gardenFailure("show", err)
	}
	notes, total, err := d.readNotes(seed.ID, "", garden.ShowNotes)
	if err != nil {
		d.logf("garden: reading the log of %s: %v", seed.ID, err)
	}
	read, err := d.readGarden(seed.ProfileID)
	if err != nil {
		return nil, gardenFailure("show", err)
	}
	if err := read.parties.withWaitOf(d.store, seed.ID); err != nil {
		return nil, gardenFailure("show", err)
	}
	var since *protocol.SeedSince
	if msg.Since != nil {
		since, err = d.seedSince(read, seed.ID, int64(*msg.Since), mark)
		if err != nil {
			return nil, gardenFailure("show", err)
		}
	}
	wire := d.seedDetailsWire(read, seed, doc)
	sessionID := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
	coverage, err := d.seedWatchCoverage(sessionID, seed.ID)
	if err != nil {
		return nil, gardenFailure("show", err)
	}
	files, err := d.seedFiles(seed.ID)
	if err != nil {
		return nil, gardenFailure("show", fmt.Errorf("read seed files: %w", err))
	}
	markEvidenceChangedSinceReport(wire.Checks, files)
	filesDir, err := d.callerSeedFileDir(ctx, seed.ID)
	if err != nil {
		return nil, gardenFailure("show", err)
	}
	var shownFilesDir *string
	if filesDir != "" {
		shownFilesDir = &filesDir
	}
	handoff, handoffNewer := d.handoffAndNewer(seed.ID)
	board, closed := d.seedBoard(read, seed.ID)
	return &protocol.SeedShowResult{
		Seed:           wire,
		Bookmark:       int(mark.head),
		Since:          since,
		Watching:       len(coverage) > 0,
		WatchingVia:    coverage,
		Notes:          notes,
		NotesTotal:     total,
		Relations:      gardenRelations(read, seed.ID),
		Handoff:        handoff,
		HandoffNewer:   handoffNewer,
		Board:          board,
		ClosedChildren: closed,
		ParentOutline:  parentOutline(read, seed),
		FilesDir:       shownFilesDir,
		Files:          files,
		References:     d.seedFileReferences(seed.ID),
		OpenAsks:       d.seedOpenAsks(seed.ID),
	}, nil
}

func (d *Daemon) handleSeedDocumentGet(client *wsClient, msg *protocol.SeedDocumentGetMessage) {
	result := protocol.SeedDocumentGetResultMessage{
		Event:     protocol.EventSeedDocumentGetResult,
		RequestID: msg.RequestID,
	}
	fail := func(err error) {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
	}
	seed, doc, err := d.readSeed(msg.SeedID)
	if err != nil {
		fail(err)
		return
	}
	read, err := d.readGarden(seed.ProfileID)
	if err != nil {
		fail(err)
		return
	}
	children := make([]garden.Seed, 0)
	for _, candidate := range read.seeds {
		for _, edge := range candidate.Edges {
			if edge.Kind == garden.EdgePartOf && edge.To == seed.ID {
				children = append(children, candidate)
				break
			}
		}
	}
	notes, notesTotal, err := d.readNotes(seed.ID, "", docstore.MaxLimit)
	if err != nil {
		fail(err)
		return
	}
	wireSeed := d.seedDetailsWire(read, seed, doc)
	if wireSeed.BodyDocJson != nil {
		parsed := attndoc.ParseTolerant([]byte(*wireSeed.BodyDocJson))
		if !parsed.RawFallback {
			if canonical, mErr := attndoc.MarshalCanonical(parsed.Doc); mErr == nil {
				wireSeed.BodyDocJson = protocol.Ptr(string(canonical))
			}
		}
	} else if d.on(setting.AttnDocsEnabled) {
		resolved := attndoc.ImportMarkdown(wireSeed.Body)
		if canonical, mErr := attndoc.MarshalCanonical(resolved); mErr == nil {
			wireSeed.BodyDocJson = protocol.Ptr(string(canonical))
		}
	}
	files, err := d.seedFiles(seed.ID)
	if err != nil {
		fail(fmt.Errorf("read seed files: %w", err))
		return
	}
	markEvidenceChangedSinceReport(wireSeed.Checks, files)
	ancestors := gardenAncestorsOf(seed, read.plots)
	related := gardenRelatedOf(seed, read.seeds, read.plots)
	result.Document = &protocol.SeedDocument{
		Seed:       wireSeed,
		Children:   read.wire(children),
		Ancestors:  read.wireWithoutBodies(ancestors),
		Related:    read.wireWithoutBodies(related),
		Notes:      notes,
		NotesTotal: notesTotal,
		Files:      files,
		References: d.seedFileReferences(seed.ID),
	}
	result.Success = true
	d.sendToClient(client, result)
}

func plotChildren(read gardenRead, plotID string) []garden.Seed {
	children := slices.Clone(read.plots.Children(plotID))
	slices.Reverse(children)
	return children
}

func (d *Daemon) seedBoard(read gardenRead, plotID string) ([]protocol.SeedBoardRow, *protocol.SeedClosedCount) {
	children := plotChildren(read, plotID)
	if len(children) == 0 {
		return nil, nil
	}
	board := []protocol.SeedBoardRow{}
	closed := &protocol.SeedClosedCount{}
	for _, child := range children {
		switch child.Status {
		case garden.StatusHarvested:
			closed.Harvested++
			continue
		case garden.StatusWithered:
			closed.Withered++
			continue
		}
		row := protocol.SeedBoardRow{Seed: read.seed(child, read.docs[child.ID]), WaitsFor: garden.Blockers(read.seeds, child.ID)}
		newest, _, err := d.readNotes(child.ID, "", 1)
		if err != nil {
			d.logf("garden: reading the newest entry of %s: %v", child.ID, err)
		}
		if len(newest) > 0 {
			row.Newest = &newest[0]
		}
		board = append(board, row)
	}
	return board, closed
}

func parentOutline(read gardenRead, seed garden.Seed) []protocol.SeedOutlinePart {
	parentID, ok := garden.ParentOf(seed)
	if !ok {
		return nil
	}
	i := slices.IndexFunc(read.seeds, func(candidate garden.Seed) bool { return candidate.ID == parentID })
	if i < 0 {
		return nil
	}
	body, err := read.daemon.readSeedBody(parentID)
	if err != nil {
		read.daemon.logf("garden: reading the body of %s: %v", parentID, err)
	}
	var outline []protocol.SeedOutlinePart
	for _, part := range garden.Outline(body) {
		outline = append(outline, protocol.SeedOutlinePart{Heading: part.Heading, Bytes: part.Bytes, Ids: part.IDs})
	}
	return outline
}

func gardenRelations(read gardenRead, id string) []protocol.SeedRelation {
	index := make(map[string]garden.Seed, len(read.seeds))
	for _, seed := range read.seeds {
		index[seed.ID] = seed
	}
	relations := garden.Relations(read.seeds, id)
	out := make([]protocol.SeedRelation, 0, len(relations))
	for _, relation := range relations {
		other := index[relation.Seed]
		out = append(out, protocol.SeedRelation{
			Label:  relation.Label,
			SeedID: relation.Seed,
			Title:  other.Title,
			Status: other.Status,
			Checks: read.checkTally(relation.Seed),
		})
	}
	return out
}

func (d *Daemon) seedLink(msg *seedLinkRequest, by who.Actor) (*protocol.SeedLinkResult, error) {
	verb := "link"
	if protocol.Deref(msg.Unlink) {
		verb = "unlink"
	}
	kind, err := garden.ParseEdgeKind(msg.Kind)
	if err != nil {
		return nil, gardenFailure(verb, err)
	}
	from := strings.TrimSpace(msg.SeedID)
	to := strings.TrimSpace(msg.ToSeedID)
	for _, id := range []string{from, to} {
		if err := garden.ValidateID(id); err != nil {
			return nil, gardenFailure(verb, err)
		}
	}
	schema, err := d.seedsCollection()
	if err != nil {
		return nil, gardenFailure(verb, err)
	}

	if verb == "link" && kind == garden.EdgePartOf {
		d.home.checkIDsMu.Lock()
		defer d.home.checkIDsMu.Unlock()
	}
	const attempts = 3
	for range attempts {
		read, err := d.readGarden(protocol.Deref(msg.ProfileID))
		if err != nil {
			return nil, gardenFailure(verb, err)
		}
		var next garden.Seed
		changed := true
		if verb == "unlink" {
			next, err = garden.Unlink(read.seeds, from, kind, to)
		} else {
			next, changed, err = garden.Link(read.seeds, from, kind, to)
		}
		if err != nil {
			return nil, gardenFailure(verb, err)
		}
		if !changed {
			return &protocol.SeedLinkResult{
				Seed: read.seed(next, read.docs[next.ID]), Changed: false,
			}, nil
		}
		if verb == "link" && kind == garden.EdgePartOf {
			next.BedID = ""
		}
		var occurrence seedEvents.Occurrence
		source := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
		payload := seedEvents.EdgePayload{
			EdgeKind: kind, TargetSeedID: to, CausedBySessionID: source, CausedBy: by.String(),
		}
		if verb == "unlink" {
			occurrence, err = seedEvents.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().EdgeUnlinked, next.ID, payload)
		} else {
			occurrence, err = seedEvents.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().EdgeLinked, next.ID, payload)
		}
		if err != nil {
			return nil, gardenFailure(verb, err)
		}
		d.lockGardenRoles()
		doc, _, err := d.writeSeedChange(*schema, next, read.docs[next.ID].Rev, seedChange{
			author: by, cause: source,
			events: plainSeedEvents(occurrence),
		})
		if err == nil {
			err = d.discardAllIneligibleGardenSeedBellsLocked()
		}
		d.unlockGardenRoles()
		if err != nil {
			if docstore.IsConflict(err) {
				continue
			}
			return nil, gardenFailure(verb, err)
		}
		return &protocol.SeedLinkResult{
			Seed: d.seedWire(next, doc), Changed: true,
		}, nil
	}
	return nil, gardenFailure(verb, protocol.Refuse(protocol.RefusalConflict,
		"%s was rewritten under all %d attempts to %s it; read it again with `{attn seed show %s}` and decide from what it says now",
		from, attempts, verb, from))
}

func (d *Daemon) seedReady(msg *seedReadyRequest) (*protocol.SeedReadyResult, error) {
	crown := strings.TrimSpace(protocol.Deref(msg.Plot))
	if crown != "" {
		if err := garden.ValidateID(crown); err != nil {
			return nil, gardenFailure("ready", err)
		}
		if _, _, err := d.readSeed(crown); err != nil {
			return nil, gardenFailure("ready", err)
		}
	}
	var result *protocol.SeedReadyResult
	var err error
	if crown == "" && !protocol.Deref(msg.All) {
		result, err = d.gardenPrime(protocol.TrimID(protocol.Deref(msg.SourceSessionID)), protocol.Deref(msg.ProfileID))
	} else {
		result, err = d.gardenReadyResult(crown, protocol.Deref(msg.ProfileID))
	}
	if err != nil {
		return nil, gardenFailure("ready", err)
	}
	return result, nil
}

func (d *Daemon) gardenReadyResult(crown string, profileID ...string) (*protocol.SeedReadyResult, error) {
	read, err := d.readGarden(profileID...)
	if err != nil {
		return nil, err
	}
	ready := make([]garden.Seed, 0, len(read.ready))
	for _, seed := range read.seeds {
		if read.ready[seed.ID] {
			ready = append(ready, seed)
		}
	}

	result := &protocol.SeedReadyResult{Scope: "garden"}
	if crown != "" {
		inPlot := map[string]bool{}
		for _, seed := range read.plots.InPlot(crown) {
			inPlot[seed.ID] = true
		}
		scoped := make([]garden.Seed, 0, len(ready))
		for _, seed := range ready {
			if inPlot[seed.ID] {
				scoped = append(scoped, seed)
			}
		}
		ready, result.Scope, result.ScopeID = scoped, "plot", crown
		if crownSeed, crownDoc, err := d.readSeed(crown); err == nil {
			row := read.row(crownSeed, crownDoc)
			result.Crown = &row
		}
	} else {
		selected := make(map[string]bool, len(ready))
		for _, seed := range ready {
			selected[seed.ID] = true
		}
		plots := garden.PlotHeaders(read.seeds, selected)
		slices.Reverse(plots)
		for _, plot := range plots {
			result.Plots = append(result.Plots, read.row(plot, read.docs[plot.ID]))
		}
	}
	slices.Reverse(ready)
	result.Seeds = read.rows(ready)
	if result.Scope == "plot" {
		for _, seed := range ready {
			if handoff := d.gardenHandoff(seed.ID); handoff != nil {
				result.Handoffs = append(result.Handoffs, *handoff)
			}
		}
	}
	return result, nil
}

func (d *Daemon) dispatchesCollection() (*docstore.CollectionSchema, error) {
	if d.store == nil {
		return nil, errors.New("no database")
	}
	return d.collectionFor(garden.Namespace, garden.CollectionDispatches)
}

func (d *Daemon) recordGardenDispatch(sessionID protocol.SessionID, crown string, dispatcherSession protocol.SessionID, cwd string, agent string, fromChief bool) error {
	observed := d.observeGardenDispatchExecution(sessionID, cwd, agent)
	return d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		return d.recordGardenDispatchProtected(protection, sessionID, crown, dispatcherSession, fromChief, observed)
	})
}

func (d *Daemon) recordGardenDispatchProtected(protection foregroundCleanupProtection, sessionID protocol.SessionID, crown string, dispatcherSession protocol.SessionID, fromChief bool, observed garden.Execution) error {
	return d.recordGardenDispatchObservedProtected(protection, sessionID, crown, dispatcherSession, fromChief, observed)
}

func (d *Daemon) observeGardenDispatchExecution(sessionID protocol.SessionID, cwd string, agent string) garden.Execution {
	sessionID = protocol.TrimID(sessionID)
	session := d.store.Get(sessionID)
	place := d.sessionPlace(sessionID)
	if session == nil {
		session = &protocol.Session{ID: sessionID, Directory: cwd, Agent: protocol.SessionAgent(agent)}
		place = d.here()
	}
	return d.observedGardenExecutionOn(session, place, d.gardenTime())
}

func (d *Daemon) recordGardenDispatchObservedProtected(_ foregroundCleanupProtection, sessionID protocol.SessionID, crown string, dispatcherSession protocol.SessionID, fromChief bool, observed garden.Execution) error {
	_, err := d.updateGardenDispatch(sessionID, func(current garden.Execution) (garden.Execution, bool, error) {
		next := mergeGardenExecution(current, observed)
		if wanted := strings.TrimSpace(crown); wanted != "" {
			if successor := protocol.TrimID(current.SupersededBy); successor != "" {
				return garden.Execution{}, false, fmt.Errorf(
					"session %s was already superseded by %s while binding it to %s", sessionID, successor, wanted)
			}
			next.Crown = wanted
		}
		if dispatcher := protocol.TrimID(dispatcherSession); dispatcher != "" {
			next.Dispatcher = d.partyOfSession(dispatcher).Actor()
		}
		next.FromChief = fromChief
		return next, true, nil
	})
	return err
}

func (d *Daemon) validateDispatchCrown(crown string, sourceSessionID protocol.SessionID) error {
	if crown == "" {
		return nil
	}
	seed, _, err := d.readSeed(crown)
	if err != nil {
		return err
	}
	if garden.Closed(seed.Status) {
		return protocol.Refuse(protocol.RefusalWrongState,
			"%s is %s, so there is no open work to dispatch at; reopen it first with `{attn seed replant %s}`",
			crown, seed.Status, crown)
	}
	if d.seedClaimHolds(seed) && seed.Tender != d.partyOfSession(sourceSessionID) {
		tender := d.partyName(seed.Tender)
		return protocol.Refuse(protocol.RefusalNotTender,
			"%s is being tended by %s, and a seed has one tender at a time; dispatching here would hand it to a new agent.\n"+
				"Wait for %s to harvest or park it, plant the work as its own seed, or say what you need on the log: {attn seed note %s -m \"…\"}",
			crown, tender, tender, crown)
	}
	return nil
}

func (d *Daemon) gardenDispatch(sessionID protocol.SessionID) (garden.Execution, bool) {
	if sessionID == "" || d.store == nil {
		return garden.Execution{}, false
	}
	schema, err := d.dispatchesCollection()
	if err != nil {
		return garden.Execution{}, false
	}
	doc, found, err := d.store.GetDocument(*schema, string(sessionID))
	if err != nil || !found {
		return garden.Execution{}, false
	}
	dispatch, err := garden.DecodeExecution(doc.Body)
	if err != nil {
		d.logf("garden: dispatch record for %s has an unreadable body: %v", sessionID, err)
		return garden.Execution{}, false
	}
	return dispatch, true
}

func (d *Daemon) gardenDispatchCrown(sessionID protocol.SessionID) (string, bool) {
	dispatch, ok := d.gardenDispatch(sessionID)
	if !ok {
		return "", false
	}
	crown := activeDispatchCrown(dispatch)
	if crown != "" {
		seed, _, err := d.readSeed(crown)
		profileID, profileErr := d.store.SessionProfileID(sessionID)
		if err != nil || profileErr != nil || seed.ProfileID != profileID {
			return "", false
		}
	}
	return crown, crown != ""
}

func (d *Daemon) gardenDispatchSeedsBySession() map[protocol.SessionID]string {
	if d.store == nil {
		return nil
	}
	d.home.dispatchSeedsMu.Lock()
	defer d.home.dispatchSeedsMu.Unlock()
	if !d.home.dispatchSeedsLoaded {
		documents, err := d.readAllDispatchDocuments()
		if err != nil {
			if !docstore.IsUndeclaredCollection(err) {
				d.logf("garden: reading dispatch records for broadcast: %v", err)
				return nil
			}
			d.home.dispatchSeeds, d.home.dispatchersBySession, d.home.dispatchFromChief, d.home.dispatchProjectionRevs, d.home.dispatchSeedsLoaded = nil, nil, nil, nil, true
			return nil
		}
		loaded := make(map[protocol.SessionID]string, len(documents))
		dispatchers := make(map[protocol.SessionID]who.Actor, len(documents))
		fromChief := map[protocol.SessionID]bool{}
		revisions := make(map[protocol.SessionID]int64, len(documents))
		for _, doc := range documents {
			revisions[protocol.SessionID(doc.ID)] = doc.Rev
			dispatch, err := garden.DecodeExecution(doc.Body)
			if err != nil {
				continue
			}
			if !dispatch.Dispatcher.IsZero() {
				dispatchers[protocol.SessionID(doc.ID)] = dispatch.Dispatcher
			}
			if crown := activeDispatchCrown(dispatch); crown != "" {
				loaded[protocol.SessionID(doc.ID)] = crown
			}
			if dispatch.FromChief {
				fromChief[protocol.SessionID(doc.ID)] = true
			}
		}
		d.home.dispatchSeeds, d.home.dispatchersBySession, d.home.dispatchFromChief, d.home.dispatchProjectionRevs = loaded, dispatchers, fromChief, revisions
		d.home.dispatchSeedsLoaded = true
	}
	return d.home.dispatchSeeds
}

func (d *Daemon) readAllDispatchDocuments() ([]docstore.Document, error) {
	var documents []docstore.Document
	after := ""
	for {
		read, _, err := d.runDocQuery(docstore.Query{
			Namespace:  garden.Namespace,
			Collection: garden.CollectionDispatches,
			Limit:      docstore.MaxLimit,
			After:      after,
		})
		if err != nil {
			return nil, err
		}
		documents = append(documents, read.Documents...)
		if len(read.Documents) < docstore.MaxLimit {
			return documents, nil
		}
		after = read.Documents[len(read.Documents)-1].ID
	}
}

func (d *Daemon) rememberDispatchProjection(sessionID protocol.SessionID, dispatch garden.Execution, rev int64) {
	d.home.dispatchSeedsMu.Lock()
	defer d.home.dispatchSeedsMu.Unlock()
	if !d.home.dispatchSeedsLoaded {
		return
	}
	if current, ok := d.home.dispatchProjectionRevs[sessionID]; ok && rev < current {
		return
	}
	nextSeeds := make(map[protocol.SessionID]string, len(d.home.dispatchSeeds)+1)
	for id, seed := range d.home.dispatchSeeds {
		nextSeeds[id] = seed
	}
	if crown := activeDispatchCrown(dispatch); crown != "" {
		nextSeeds[sessionID] = crown
	} else {
		delete(nextSeeds, sessionID)
	}
	nextChief := make(map[protocol.SessionID]bool, len(d.home.dispatchFromChief)+1)
	for id := range d.home.dispatchFromChief {
		nextChief[id] = true
	}
	if dispatch.FromChief {
		nextChief[sessionID] = true
	} else {
		delete(nextChief, sessionID)
	}
	nextDispatchers := make(map[protocol.SessionID]who.Actor, len(d.home.dispatchersBySession)+1)
	for id, dispatcher := range d.home.dispatchersBySession {
		nextDispatchers[id] = dispatcher
	}
	if !dispatch.Dispatcher.IsZero() {
		nextDispatchers[sessionID] = dispatch.Dispatcher
	} else {
		delete(nextDispatchers, sessionID)
	}
	if d.home.dispatchProjectionRevs == nil {
		d.home.dispatchProjectionRevs = map[protocol.SessionID]int64{}
	}
	d.home.dispatchSeeds = nextSeeds
	d.home.dispatchersBySession = nextDispatchers
	d.home.dispatchFromChief = nextChief
	d.home.dispatchProjectionRevs[sessionID] = rev
}

func (d *Daemon) gardenDispatchersBySession() map[protocol.SessionID]who.Actor {
	d.gardenDispatchSeedsBySession()
	d.home.dispatchSeedsMu.Lock()
	defer d.home.dispatchSeedsMu.Unlock()
	return d.home.dispatchersBySession
}

func (d *Daemon) liveDelegateDispatchers() map[protocol.SessionID]protocol.SessionID {
	dispatchers := make(map[protocol.SessionID]protocol.SessionID)
	for delegate, actor := range d.gardenDispatchersBySession() {
		if dispatcher, live := d.sessionOfActor(actor); live {
			if pid, err := d.store.SessionProfileID(delegate); err == nil && d.profileStore(pid).GetSession(delegate) != nil {
				dispatchers[delegate] = dispatcher
			}
		}
	}
	return dispatchers
}

func (d *Daemon) gardenDispatchesFromChief() map[protocol.SessionID]bool {
	d.gardenDispatchSeedsBySession()
	d.home.dispatchSeedsMu.Lock()
	defer d.home.dispatchSeedsMu.Unlock()
	return d.home.dispatchFromChief
}

func (d *Daemon) decorateSessionSeed(session *protocol.Session, seedBySession map[protocol.SessionID]string) {
	if session == nil {
		return
	}
	if seed := seedBySession[session.ID]; seed != "" {
		if owned, _, err := d.readSeed(seed); err != nil || owned.ProfileID != session.ProfileID {
			session.SeedID = nil
			return
		}
		session.SeedID = protocol.Ptr(seed)
		return
	}
	session.SeedID = nil
}

func (d *Daemon) decorateSessionDispatcher(session *protocol.Session, dispatcherBySession map[protocol.SessionID]who.Actor, parties parties) {
	if session == nil {
		return
	}
	dispatcher, dispatched := dispatcherBySession[session.ID]
	session.Dispatcher = nil
	if dispatched {
		session.Dispatcher = protocol.Ptr(parties.actor(dispatcher))
	}
	session.DispatcherSessionID, session.ClosedDispatchers = d.chainAbove(dispatcher, dispatcherBySession, parties)
}

func (d *Daemon) chainAbove(dispatcher who.Actor, dispatchers map[protocol.SessionID]who.Actor, parties parties) (*protocol.SessionID, []protocol.ClosedDispatcher) {
	first, entry := d.dispatcherSession(dispatcher, parties)
	if first == "" {
		return nil, nil
	}
	var closed []protocol.ClosedDispatcher
	for entry != nil && !slices.ContainsFunc(closed, func(c protocol.ClosedDispatcher) bool { return c.Entry.ID == entry.ID }) {
		link := protocol.ClosedDispatcher{Entry: *entry}
		if role, err := d.store.SessionDelegationRole(entry.ID); err != nil {
			d.logf("garden: read the delegation role of closed dispatcher %s: %v", entry.ID, err)
		} else {
			link.DelegationRole = role
		}
		above, dispatched := dispatchers[entry.ID]
		if dispatched {
			link.Dispatcher = protocol.Ptr(parties.actor(above))
		}
		var next protocol.SessionID
		next, entry = d.dispatcherSession(above, parties)
		if next != "" {
			link.DispatcherSessionID = protocol.Ptr(next)
		}
		closed = append(closed, link)
	}
	return protocol.Ptr(first), closed
}

func (d *Daemon) projectDelegatesBelow(dispatcher protocol.SessionID) {
	dispatchers := d.gardenDispatchersBySession()
	for _, session := range d.store.List("") {
		if dispatchedThrough(session.ID, dispatcher, dispatchers) {
			d.projectSessionStateChanged(session.ID)
		}
	}
}

func dispatchedThrough(delegate, dispatcher protocol.SessionID, dispatchers map[protocol.SessionID]who.Actor) bool {
	return slices.Contains(dispatcherChain(delegate, dispatchers), dispatcher)
}

func dispatchRoot(session protocol.SessionID, dispatchers map[protocol.SessionID]who.Actor) protocol.SessionID {
	chain := dispatcherChain(session, dispatchers)
	if len(chain) == 0 {
		return session
	}
	return chain[len(chain)-1]
}

func dispatcherChain(delegate protocol.SessionID, dispatchers map[protocol.SessionID]who.Actor) []protocol.SessionID {
	var chain []protocol.SessionID
	seen := map[protocol.SessionID]bool{delegate: true}
	for at := delegate; ; {
		party, isParty := dispatchers[at].Party()
		above, isSession := party.Session()
		if !isParty || !isSession || seen[above] {
			return chain
		}
		seen[above] = true
		chain = append(chain, above)
		at = above
	}
}

func (d *Daemon) dispatcherSession(dispatcher who.Actor, parties parties) (protocol.SessionID, *protocol.SessionLedgerEntry) {
	if sessionID, live := d.sessionOfActor(dispatcher); live {
		return sessionID, nil
	}
	party, isParty := dispatcher.Party()
	sessionID, isSession := party.Session()
	if !isParty || !isSession {
		return "", nil
	}
	if d.isWaitingTender(parties, party) {
		return sessionID, nil
	}
	if entry := d.closedSessionOf(parties, party); entry != nil {
		return sessionID, entry
	}
	return "", nil
}

func (d *Daemon) gardenPrime(sessionID protocol.SessionID, profileID ...string) (*protocol.SeedReadyResult, error) {
	crown := ""
	if at, ok := d.gardenDispatchCrown(protocol.TrimID(sessionID)); ok {
		if _, _, err := d.readSeed(at); err == nil {
			crown = at
		}
	}
	return d.gardenReadyResult(crown, profileID...)
}

func (d *Daemon) seedTransition(msg *protocol.SeedTransitionMessage, by who.Actor) (*protocol.SeedTransitionResult, error) {
	verb, err := garden.ParseVerb(msg.Verb)
	if err != nil {
		return nil, gardenFailure(strings.TrimSpace(msg.Verb), err)
	}
	ask, sessionID, err := d.seedTransitionAsk(msg, verb, by)
	if err != nil {
		return nil, gardenFailure(string(verb), err)
	}
	if harvestWhenRequested(msg) {
		seed, doc, details, err := d.applyHarvestWhenRequest(msg, verb, ask, protocol.SessionID(sessionID))
		if err != nil {
			return nil, gardenFailure(string(verb), err)
		}
		result := &protocol.SeedTransitionResult{Seed: d.seedWire(seed, doc),
			Moved: protocol.Ptr(details.Moved), Noted: details.Noted, Audit: details.Audit, PlotEmptied: details.PlotEmptied, RingRecipients: details.RingRecipients,
			ClosedAsks: details.ClosedAsks}
		if details.Moved && garden.Closed(seed.Status) {
			_, result.Unblocked = d.seedUnblocked(seed.ID)
		}
		return result, nil
	}
	seed, doc, details, err := d.applySeedTransitionDetailed(
		msg.SeedID, verb, ask, protocol.Deref(msg.Comment))
	if err != nil {
		return nil, gardenFailure(string(verb), err)
	}
	result := &protocol.SeedTransitionResult{
		Seed: d.seedWire(seed, doc), Moved: protocol.Ptr(details.Moved),
		Noted: details.Noted, Audit: details.Audit, PlotEmptied: details.PlotEmptied, RingRecipients: details.RingRecipients,
		ClosedAsks: details.ClosedAsks,
	}
	if verb == garden.VerbTend {
		result.Handoff = d.gardenHandoff(seed.ID)
	}
	if details.Moved && garden.Closed(seed.Status) {
		_, result.Unblocked = d.seedUnblocked(seed.ID)
		result.LiveDelegate = d.liveDelegateToClose(seed, protocol.SessionID(sessionID))
	}

	return result, nil
}

func (d *Daemon) liveDelegateToClose(seed garden.Seed, callerSessionID protocol.SessionID) *protocol.SessionID {
	callerSessionID = protocol.TrimID(callerSessionID)
	execID := protocol.TrimID(seed.LastExecutionID)
	if callerSessionID == "" || execID == "" || execID == callerSessionID {
		return nil
	}
	if _, ok := d.gardenDispatch(execID); !ok {
		return nil
	}
	live := d.profileStore(seed.ProfileID).GetSession(execID)
	if live == nil || !d.sessionHasLiveWorker(live.ID) {
		return nil
	}
	if d.mayActOnSession(callerSessionID, live, "close") != nil || d.sessionCloseError(live.ID) != nil {
		return nil
	}
	return protocol.Ptr(execID)
}

func (d *Daemon) seedTransitionAsk(msg *protocol.SeedTransitionMessage, verb garden.Verb, by who.Actor) (garden.Ask, string, error) {
	sessionID := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
	ask := garden.Ask{
		Actor:        by,
		Reason:       protocol.Deref(msg.Reason),
		Force:        protocol.Deref(msg.Force),
		CauseSession: sessionID,
	}
	assignee := strings.TrimSpace(protocol.Deref(msg.Assignee))
	if assignee == "" {
		ask.Claimant, _ = ask.Actor.Party()
		return ask, string(sessionID), nil
	}
	if verb != garden.VerbTend {
		return garden.Ask{}, "", protocol.Refuse(protocol.RefusalInvalidInput, "--for names who claims a seed, so only tend takes it: {attn seed tend %s --for %s}", msg.SeedID, assignee)
	}
	seed, _, err := d.readSeed(msg.SeedID)
	if err != nil {
		return garden.Ask{}, "", err
	}
	member, err := d.crewMemberNamed(seed.ProfileID, assignee)
	if err != nil {
		return garden.Ask{}, "", err
	}
	ask.Claimant = who.Member(member.Key)
	return ask, string(sessionID), nil
}

func (d *Daemon) applySeedTransition(id string, verb garden.Verb, ask garden.Ask) (garden.Seed, docstore.Document, error) {
	seed, doc, _, err := d.applySeedTransitionDetailed(id, verb, ask, "")
	return seed, doc, err
}

type seedTransitionDetails struct {
	PlotEmptied    *protocol.Seed
	Moved          bool
	Noted          *protocol.SeedNote
	RingRecipients []string
	Audit          *protocol.SeedNote
	Comment        *protocol.SeedNote
	ClosedAsks     []protocol.SeedClosedAsk
}

func (d *Daemon) applySeedTransitionDetailed(
	id string, verb garden.Verb, ask garden.Ask, comment string,
) (garden.Seed, docstore.Document, seedTransitionDetails, error) {
	return d.applySeedTransitionDetailedAsAtRevision(id, verb, ask, comment, 0)
}

var errSeedRevisionMoved = errors.New("")

func (d *Daemon) applySeedTransitionDetailedAsAtRevision(
	id string, verb garden.Verb, ask garden.Ask, comment string, expectedRev int64,
) (garden.Seed, docstore.Document, seedTransitionDetails, error) {
	var seed garden.Seed
	var doc docstore.Document
	var notes seedTransitionDetails
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		var err error
		seed, doc, notes, err = d.applySeedTransitionDetailedAsAtRevisionProtected(protection, id, verb, ask, comment, expectedRev)
		return err
	})
	return seed, doc, notes, err
}

func (d *Daemon) applySeedTransitionDetailedAsAtRevisionProtected(
	protection foregroundCleanupProtection,
	id string, verb garden.Verb, ask garden.Ask, comment string, expectedRev int64,
) (garden.Seed, docstore.Document, seedTransitionDetails, error) {
	if verb == garden.VerbTend {
		key, _ := ask.Claimant.Member()
		if retired, ok := d.retiredCrewMember(key.String()); ok {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, retiredMemberError(retired)
		}
	}
	comment = strings.TrimSpace(comment)
	if comment != "" && verb != garden.VerbPark {
		return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, protocol.Refuse(protocol.RefusalInvalidInput,
			"a lifecycle comment belongs to Park; use `{attn seed note %s -m \"…\"}` for %s", id, verb)
	}
	if comment != "" {
		if err := garden.ValidateNote(comment); err != nil {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
		}
	}
	schema, err := d.seedsCollection()
	if err != nil {
		return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
	}
	var tending gardenObservation
	if verb == garden.VerbTend {
		if working, ok := d.liveSessionOf(ask.Claimant); ok {
			tending = d.observeGardenSession(working)
		}
	}
	d.lockGardenRoles()
	defer d.unlockGardenRoles()
	const attempts = 3
	for range attempts {
		seed, doc, err := d.readSeed(id)
		if err != nil {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
		}
		if expectedRev > 0 && doc.Rev != expectedRev {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, protocol.Refuse(protocol.RefusalConflict,
				"%s changed since it was read; refresh the garden%w", id, errSeedRevisionMoved)
		}
		var read gardenRead
		var children []garden.Seed
		if verb == garden.VerbHarvest || verb == garden.VerbWither {
			read, err = d.readGarden(seed.ProfileID)
			if err != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
			}
			children = garden.OpenChildren(read.seeds, seed.ID)
		}
		outcome, err := garden.Transition(seed, verb, ask, gardenStanding{daemon: d, profileID: seed.ProfileID}, children)
		if err != nil {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
		}
		next := outcome.Seed
		if verb == garden.VerbHarvest && outcome.Moved && ask.Actor != who.User() {
			if err := d.refuseReleaseWithOpenAsks(seed.ID, string(verb)); err != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
			}
		}
		if (verb == garden.VerbPark || verb == garden.VerbReplant) && outcome.Moved && !seed.Tender.IsZero() && ask.Actor == seed.Tender.Actor() {
			if err := d.refuseReleaseWithOpenAsks(seed.ID, string(verb)); err != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
			}
		}
		if working, ok := d.liveSessionOf(ask.Claimant); verb == garden.VerbTend && ok &&
			(outcome.Moved || working != protocol.TrimID(seed.LastExecutionID)) {
			execution, executionErr := d.ensureObservedGardenExecution(working, tending)
			if executionErr != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, executionErr
			}
			next.LastExecutionID = execution.SessionID
		}
		cause := protocol.TrimID(ask.CauseSession)
		if cause == "" {
			cause, _ = d.sessionOfActor(ask.Actor)
		}
		if !outcome.Moved {
			if next.LastExecutionID != seed.LastExecutionID {
				written, _, err := d.writeSeedChangeProtected(protection, *schema, next, doc.Rev, seedChange{author: ask.Actor, cause: cause})
				if docstore.IsConflict(err) && expectedRev == 0 {
					continue
				}
				if docstore.IsConflict(err) {
					return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, protocol.Refuse(protocol.RefusalConflict,
						"%s changed while the transition was being applied; refresh the garden%w", id, errSeedRevisionMoved)
				}
				if err != nil {
					return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
				}
				seed, doc = next, written
			}
			details := seedTransitionDetails{}
			if reason := strings.TrimSpace(ask.Reason); reason != "" && reason != seed.Reason {
				note, err := d.appendSeedNote(seed.ID, reason, ask.Actor, "", nil, false, ask.CauseSession)
				if err != nil {
					return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
				}
				details.Noted = &note
			}
			if comment != "" {
				note, err := d.appendSeedNote(seed.ID, comment, ask.Actor, "", nil, false, ask.CauseSession)
				if err != nil {
					return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
				}
				details.Comment = &note
			}
			return seed, doc, details, nil
		}
		if next.Status != seed.Status {
			next.StateChangedAt = formatGardenTime(d.gardenTime())
		}
		var written docstore.Document
		notes := seedTransitionDetails{Moved: true}
		if d.home.beforeSeedMoveWrite != nil {
			d.home.beforeSeedMoveWrite(id)
		}
		lifecycleOccurrence := gardenSeedLifecycleOccurrence
		if ask.SuppressNotification {
			lifecycleOccurrence = quietGardenSeedLifecycleOccurrence
		}
		notified := seedCause{session: cause, by: ask.Actor, notifiedSession: ask.DirectlyNotifiedSession}
		if id := protocol.TrimID(ask.DirectlyNotifiedSession); id != "" {
			notified.directlyNotified = d.partyOfSession(id)
		}
		lifecycle, err := lifecycleOccurrence(verb, next.ID, notified)
		if err != nil {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
		}
		detail := strings.TrimSpace(ask.Reason)
		if comment != "" {
			detail = comment
		}
		if outcome.Displaced != nil {
			detail = joinEntryDetail(detail, d.seedMoveAuditBody(next, verb, ask.Actor, *outcome.Displaced, outcome.By))
		}
		change := seedChange{author: ask.Actor, cause: cause, events: []seedEvent{{occurrence: lifecycle, detail: detail}}}
		if seed.HarvestWhen != nil && next.HarvestWhen == nil {
			cleared, eventErr := seedEvents.Occur(
				gardenSeedEventModel(), gardenSeedEventVocabulary().HarvestWhenCleared, next.ID,
				seedEvents.HarvestWhenPayload{
					PullRequestID: seed.HarvestWhen.PullRequest, CausedBySessionID: cause, CausedBy: ask.Actor.String(),
				},
			)
			if eventErr != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, eventErr
			}
			change.events = append(change.events, seedEvent{occurrence: cleared})
		}
		var plot *garden.Seed
		if garden.Closed(next.Status) {
			read = read.withSeed(next, doc)
			if parent, ok := garden.ParentOf(next); ok && len(garden.OpenChildren(read.seeds, parent)) == 0 {
				for _, candidate := range read.seeds {
					if candidate.ID == parent {
						plot = &candidate
						break
					}
				}
			}
			if !ask.SuppressNotification {
				for _, freed := range garden.Unblocks(read.seeds, next.ID) {
					unblocked, eventErr := seedEvents.Occur(
						gardenSeedEventModel(), gardenSeedEventVocabulary().Unblocked, freed.ID,
						seedEvents.UnblockedPayload{BlockerSeedID: next.ID, CausedBySessionID: cause, CausedBy: ask.Actor.String()},
					)
					if eventErr != nil {
						return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, eventErr
					}
					change.events = append(change.events, seedEvent{occurrence: unblocked, detail: next.ID + " " + next.Status})
				}
			}
		}
		if plot != nil {
			closer := d.actorName(ask.Actor)
			change.entries = append(change.entries, seedMoveNote{
				Note: garden.Note{Seed: plot.ID, Kind: garden.NoteKindNote,
					Body:   fmt.Sprintf("All child seeds under %s are closed; the last, %s, was %s by %s. The plot stays %s; close it or plan its next step.", plot.ID, next.ID, next.Status, closer, plot.Status),
					Author: ask.Actor},
				AttentionRequested: true, CausedBySessionID: cause,
			})
		}
		var entries []protocol.SeedNote
		written, entries, err = d.writeSeedChangeProtected(protection, *schema, next, doc.Rev, change)
		if err == nil && outcome.Displaced != nil {
			for i := range entries {
				if entries[i].SeedID == next.ID && entries[i].Kind == garden.NoteKindMove {
					notes.Audit = &entries[i]
				}
			}
		}
		if err == nil {
			if plot != nil {
				wire := read.seed(*plot, read.docs[plot.ID])
				notes.PlotEmptied = &wire
			}
			d.queueConversationKeepIfReferenceMoved(seed, next)
			if garden.Closed(next.Status) {
				notes.ClosedAsks = d.closeSeedAsks(next, ask.Actor)
				if err := d.stopSeedPullRequestWatches(next.ID); err != nil {
					return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, fmt.Errorf(
						"%s succeeded, but its pull request watches could not be stopped: %w", verb, err)
				}
			}
			if err := d.discardAllIneligibleGardenSeedBellsLocked(); err != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, fmt.Errorf(
					"%s succeeded, but stale pending Garden updates could not be cleared: %w", verb, err)
			}
			notes.RingRecipients, err = d.seedOccurrenceRecipients(change.occurrences()...)
			if err != nil {
				return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
			}
			if plot != nil {
				recipients, err := d.seedParties(plot.ID, cause)
				if err != nil {
					return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
				}
				notes.RingRecipients = append(notes.RingRecipients, recipients...)
				slices.Sort(notes.RingRecipients)
				notes.RingRecipients = slices.Compact(notes.RingRecipients)
			}
			return next, written, notes, nil
		}
		if !docstore.IsConflict(err) {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, err
		}
		if expectedRev > 0 {
			return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, protocol.Refuse(protocol.RefusalConflict,
				"%s changed while the transition was being applied; refresh the garden%w", id, errSeedRevisionMoved)
		}
	}
	return garden.Seed{}, docstore.Document{}, seedTransitionDetails{}, protocol.Refuse(protocol.RefusalConflict,
		"%s was rewritten under all %d attempts to %s it; read it again with `{attn seed show %s}` and decide from what it says now",
		id, attempts, verb, id)
}

func (d *Daemon) forcedSeedMoveBody(seedID string, verb garden.Verb, actor who.Actor, displaced who.Party) string {
	return fmt.Sprintf("%s forced `attn seed %s %s`; %s held the seed.",
		d.actorName(actor), verb, seedID, d.partyName(displaced))
}

type seedMoveNote struct {
	garden.Note
	AttentionRequested bool
	CausedBySessionID  protocol.SessionID
}

func (d *Daemon) notesCollection() (*docstore.CollectionSchema, error) {
	if d.store == nil {
		return nil, errors.New("no database")
	}
	return d.collectionFor(garden.Namespace, garden.CollectionNotes)
}

func (d *Daemon) seedNote(msg *protocol.SeedNoteMessage, by who.Actor) (*protocol.SeedNoteResult, error) {
	authorSession := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
	ring := protocol.Deref(msg.Ring)
	var recipients []string
	var note protocol.SeedNote
	var err error
	if ring {
		d.lockGardenRoles()
		recipients, err = d.seedParties(strings.TrimSpace(msg.SeedID), authorSession)
	}
	if err == nil {
		note, err = d.appendSeedNote(
			msg.SeedID,
			msg.Body,
			by,
			protocol.Deref(msg.Kind),
			linkedDocumentFromProtocol(msg.Document),
			ring,
			authorSession,
		)
	}
	if ring {
		d.unlockGardenRoles()
	}
	if err != nil {
		return nil, gardenFailure("note", err)
	}
	result, err := widen[protocol.SeedNoteResult](note)
	if err != nil {
		return nil, err
	}
	result.RingRecipients = recipients
	return &result, nil
}

func resolveNoteDocument(kind string, document *garden.LinkedDocument, body string) (*garden.LinkedDocument, string, error) {
	if !garden.CarriesDocument(kind) {
		if document != nil {
			return nil, "", protocol.Refuse(protocol.RefusalInvalidInput,
				"a %s note carries no linked document; `{attn seed attach}` and `{attn seed detach}` are what associate a document", kind)
		}
		return nil, body, nil
	}
	if document == nil {
		return nil, "", protocol.Refuse(protocol.RefusalInvalidInput, "a %s note needs the linked document it %ses; the kinds are %s",
			kind, kind, strings.Join(garden.DocumentKinds, ", "))
	}
	validated, err := garden.ValidateLinkedDocument(*document)
	if err != nil {
		return nil, "", err
	}
	if strings.TrimSpace(body) == "" {
		body = garden.DefaultNoteBody(kind, validated)
	}
	return &validated, body, nil
}

func (d *Daemon) appendSeedNote(
	seedID string, body string, author who.Actor, kindName string,
	document *garden.LinkedDocument,
	attentionRequested bool,
	causedBySessionID protocol.SessionID,
) (protocol.SeedNote, error) {
	kind, err := garden.ParseNoteKind(kindName)
	if err != nil {
		return protocol.SeedNote{}, err
	}
	document, body, err = resolveNoteDocument(kind, document, body)
	if err != nil {
		return protocol.SeedNote{}, err
	}
	if err := garden.ValidateNote(body); err != nil {
		return protocol.SeedNote{}, err
	}
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return protocol.SeedNote{}, err
	}
	note := garden.Note{
		Seed:     seed.ID,
		Kind:     kind,
		Body:     body,
		Author:   author,
		Document: document,
	}
	written, doc, err := d.mintAndWriteNote(note, attentionRequested, causedBySessionID, d.store.CommitDocumentWriteWithEvents)
	if err != nil {
		return protocol.SeedNote{}, err
	}
	return noteToProtocol(d.partiesNow(), written, doc), nil
}

func (d *Daemon) mintAndWriteNote(
	note garden.Note, attentionRequested bool, causedBySessionID protocol.SessionID,
	commit func(store.DocumentWrite, store.BusEvent, []store.BusEvent, time.Time) (store.DocumentWriteResult, []int64, error),
) (garden.Note, docstore.Document, error) {
	const mintAttempts = 3
	var lastErr error
	for range mintAttempts {
		log, err := d.seedChangeLog(seedChange{entries: []seedMoveNote{{
			Note: note, AttentionRequested: attentionRequested, CausedBySessionID: causedBySessionID,
		}}})
		if err != nil {
			return note, docstore.Document{}, err
		}
		entry, now := log.commits[0], d.clock.Wall()
		written, eventSeqs, err := commit(entry.Write, entry.Fact, log.events, now)
		if err != nil {
			if !docstore.IsConflict(err) {
				return note, docstore.Document{}, err
			}
			lastErr = err
			continue
		}
		d.announceGardenCommit(eventSeqs)
		return log.entries[0], docstore.Document{
			ID: entry.Write.ID, Body: entry.Write.Body, Rev: written.Rev, CreatedAt: now, UpdatedAt: now,
		}, nil
	}
	return note, docstore.Document{}, fmt.Errorf(
		"minted %d note ids and every one was taken, which a working random source does not do: %w", mintAttempts, lastErr)
}

func (d *Daemon) mintNoteID() (string, error) {
	if d.home.gardenMintNoteID != nil {
		return d.home.gardenMintNoteID()
	}
	return garden.NewNoteID()
}

func (d *Daemon) seedNotesRead(msg *seedNotesRequest) (*protocol.SeedNotesResult, error) {
	result, err := d.seedNotes(msg)
	if err != nil {
		return nil, gardenFailure("notes", err)
	}
	d.consumeSeedBell(protocol.Deref(msg.SourceSessionID), msg.SeedID)
	return result, nil
}

func (d *Daemon) seedNotes(msg *seedNotesRequest) (*protocol.SeedNotesResult, error) {
	mark, err := d.takeGardenBookmark()
	if err != nil {
		return nil, err
	}
	seed, _, err := d.readSeed(msg.SeedID)
	if err != nil {
		return nil, err
	}
	kind := ""
	if msg.Kind != nil {
		if kind, err = garden.ParseEntryKind(*msg.Kind); err != nil {
			return nil, err
		}
	}
	if msg.Since != nil && !mark.expired(int64(*msg.Since)) {
		read, err := d.readGarden(seed.ProfileID)
		if err != nil {
			return nil, err
		}
		entries, err := d.readEntriesSince(read, seed.ID, int64(*msg.Since), mark)
		if err != nil {
			return nil, err
		}
		entries = entriesOfKind(entries, kind)
		return &protocol.SeedNotesResult{Notes: entries, Total: len(entries), Bookmark: int(mark.head)}, nil
	}
	limit := gardenSnapshotLimit
	if msg.Limit != nil && *msg.Limit > 0 {
		limit = *msg.Limit
	}
	notes, total, err := d.readNotes(seed.ID, kind, limit)
	if err != nil {
		return nil, err
	}
	result := &protocol.SeedNotesResult{Notes: notes, Total: total, Bookmark: int(mark.head)}
	if msg.Since != nil {
		result.Expired = d.expiredSince(mark)
	}
	return result, nil
}

func (d *Daemon) readNotes(seedID, kind string, limit int) ([]protocol.SeedNote, int, error) {
	if d.store == nil {
		return nil, 0, errors.New("no database")
	}
	filters := []docstore.Filter{{Field: "seed", Op: docstore.OpEq, Value: seedID}}
	if kind != "" {
		filters = append(filters, docstore.Filter{Field: "kind", Op: docstore.OpEq, Value: kind})
	}
	read, _, err := d.runDocQuery(docstore.Query{
		Namespace:  garden.Namespace,
		Collection: garden.CollectionNotes,
		Filters:    filters,
		Sort:       &docstore.Sort{Field: docstore.FieldCreatedAt, Desc: true},
		Limit:      limit,
	})
	if err != nil {
		return nil, 0, err
	}
	notes := make([]protocol.SeedNote, 0, len(read.Documents))
	parties := d.partiesNow()
	for _, doc := range read.Documents {
		note, err := garden.DecodeNote(doc.Body)
		if err != nil {
			d.logf("garden: note %s has an unreadable body: %v", doc.ID, err)
			continue
		}
		notes = append(notes, noteToProtocol(parties, note, doc))
	}
	total := len(notes)
	counted, found, err := d.store.CountQuery(docstore.Query{
		Namespace: garden.Namespace, Collection: garden.CollectionNotes,
		Filters: filters,
	})
	if err == nil && found {
		total = counted.Count
	}
	return notes, total, nil
}

func (d *Daemon) readNotesDomain(seedID string) ([]garden.Note, error) {
	if d.store == nil {
		return nil, errors.New("no database")
	}
	page := docstore.MaxLimit
	notes := []garden.Note{}
	after := ""
	for {
		read, _, err := d.runDocQuery(docstore.Query{
			Namespace:  garden.Namespace,
			Collection: garden.CollectionNotes,
			Filters:    []docstore.Filter{{Field: "seed", Op: docstore.OpEq, Value: seedID}},
			Sort:       &docstore.Sort{Field: docstore.FieldCreatedAt, Desc: true},
			Limit:      page,
			After:      after,
		})
		if err != nil {
			return nil, err
		}
		for _, doc := range read.Documents {
			note, err := garden.DecodeNote(doc.Body)
			if err != nil {
				d.logf("garden: note %s has an unreadable body: %v", doc.ID, err)
				continue
			}
			notes = append(notes, note)
		}
		if len(read.Documents) < page {
			return notes, nil
		}
		after = read.Documents[len(read.Documents)-1].ID
	}
}

func (d *Daemon) freshestHandoff(seedID string) (*protocol.SeedNote, time.Time, error) {
	if d.store == nil {
		return nil, time.Time{}, errors.New("no database")
	}
	read, _, err := d.runDocQuery(docstore.Query{
		Namespace:  garden.Namespace,
		Collection: garden.CollectionNotes,
		Filters: []docstore.Filter{
			{Field: "seed", Op: docstore.OpEq, Value: seedID},
			{Field: "kind", Op: docstore.OpEq, Value: garden.NoteKindHandoff},
		},
		Sort:  &docstore.Sort{Field: docstore.FieldCreatedAt, Desc: true},
		Limit: 1,
	})
	if err != nil {
		return nil, time.Time{}, err
	}
	if len(read.Documents) == 0 {
		return nil, time.Time{}, nil
	}
	doc := read.Documents[0]
	note, err := garden.DecodeNote(doc.Body)
	if err != nil {
		return nil, time.Time{}, fmt.Errorf("note %s has an unreadable body: %w", doc.ID, err)
	}
	wire := noteToProtocol(d.partiesNow(), note, doc)
	return &wire, doc.CreatedAt, nil
}

func (d *Daemon) gardenHandoff(seedID string) *protocol.SeedNote {
	handoff, _, err := d.freshestHandoff(seedID)
	if err != nil {
		d.logf("garden: reading the freshest handoff on %s: %v", seedID, err)
		return nil
	}
	return handoff
}

func (d *Daemon) handoffAndNewer(seedID string) (*protocol.SeedNote, *int) {
	handoff, at, err := d.freshestHandoff(seedID)
	if err != nil {
		d.logf("garden: reading the freshest handoff on %s: %v", seedID, err)
		return nil, nil
	}
	if handoff == nil {
		return nil, nil
	}
	newer, found, err := d.store.CountQuery(docstore.Query{
		Namespace: garden.Namespace, Collection: garden.CollectionNotes,
		Filters: []docstore.Filter{
			{Field: "seed", Op: docstore.OpEq, Value: seedID},
			{Field: docstore.FieldCreatedAt, Op: docstore.OpGt, Value: at},
		},
	})
	if err != nil || !found {
		d.logf("garden: counting the entries after the handoff on %s: %v", seedID, err)
		return handoff, nil
	}
	return handoff, protocol.Ptr(newer.Count)
}

func noteToProtocol(parties parties, note garden.Note, doc docstore.Document) protocol.SeedNote {
	wire := protocol.SeedNote{
		ID:        note.ID,
		SeedID:    note.Seed,
		Kind:      note.Kind,
		Body:      note.Body,
		Author:    parties.actor(note.Author),
		CreatedAt: doc.CreatedAt.UTC().Format(time.RFC3339),
	}
	if note.Document != nil {
		wire.Document = linkedDocumentToProtocol(*note.Document)
	}
	return wire
}

func linkedDocumentToProtocol(a garden.LinkedDocument) *protocol.SeedLinkedDocument {
	wire := &protocol.SeedLinkedDocument{Kind: a.Kind}
	if a.NotebookDocumentID != "" {
		wire.NotebookDocumentID = protocol.Ptr(a.NotebookDocumentID)
	}
	if a.Repository != "" {
		wire.Repository = protocol.Ptr(a.Repository)
	}
	if a.Path != "" {
		wire.Path = protocol.Ptr(a.Path)
	}
	if a.URL != "" {
		wire.URL = protocol.Ptr(a.URL)
	}
	return wire
}

func linkedDocumentFromProtocol(wire *protocol.SeedLinkedDocument) *garden.LinkedDocument {
	if wire == nil {
		return nil
	}
	return &garden.LinkedDocument{
		Kind:               wire.Kind,
		NotebookDocumentID: protocol.Deref(wire.NotebookDocumentID),
		Repository:         protocol.Deref(wire.Repository),
		Path:               protocol.Deref(wire.Path),
		URL:                protocol.Deref(wire.URL),
	}
}

func (d *Daemon) sendGardenResponse(conn net.Conn, resp protocol.Response) {
	if err := json.NewEncoder(conn).Encode(resp); err != nil {
		d.logf("garden: writing response: %v", err)
	}
}

func (d *Daemon) handleSeedTransition(call socketCall, msg *protocol.SeedTransitionMessage) {
	conn, by := call.conn, call.by.Actor()
	result, err := d.seedTransition(msg, by)
	if err != nil {
		d.sendRefusal(conn, err.Error(), err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, SeedTransitionResult: result})
}

func (d *Daemon) handleSeedNote(call socketCall, msg *protocol.SeedNoteMessage) {
	conn, by := call.conn, call.by.Actor()
	result, err := d.seedNote(msg, by)
	if err != nil {
		d.sendRefusal(conn, err.Error(), err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, SeedNoteResult: result})
}
