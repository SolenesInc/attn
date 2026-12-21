package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	seedEvents "github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

// Idle window for coalescing inline seed A1 edits into one BodyVersion and BodyEdited entry (s-vyq4pd D3).
const seedBodyCoalesceIdleWindow = 60 * time.Second

type seedCoalesceWindow struct {
	version    int
	lastEditAt time.Time
}

type seedBodyCoalescer struct {
	mu      sync.Mutex
	entries map[string]seedCoalesceWindow
}

func (c *seedBodyCoalescer) get(seedID string) (seedCoalesceWindow, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.entries == nil {
		return seedCoalesceWindow{}, false
	}
	w, ok := c.entries[seedID]
	return w, ok
}

func (c *seedBodyCoalescer) record(seedID string, version int, at time.Time) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.entries == nil {
		c.entries = map[string]seedCoalesceWindow{}
	}
	c.entries[seedID] = seedCoalesceWindow{version: version, lastEditAt: at}
}

func (c *seedBodyCoalescer) close(seedID string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.entries, seedID)
}

func (d *Daemon) closeSeedBodyCoalesce(seedID string) {
	d.home.seedBodyCoalesce.close(seedID)
}

type seedBodyConflictError string

func (e seedBodyConflictError) Error() string { return string(e) }

func (d *Daemon) bodyVersionsCollection() (*docstore.CollectionSchema, error) {
	return d.collectionFor(garden.Namespace, garden.CollectionBodyVersions)
}

func (d *Daemon) seedBodiesCollection() (*docstore.CollectionSchema, error) {
	if d.store == nil {
		return nil, errors.New("no database")
	}
	return d.collectionFor(garden.Namespace, garden.CollectionSeedBodies)
}

func seedBodyCommit(schema docstore.CollectionSchema, id, body string, planting bool) (store.DocumentCommit, error) {
	encoded, err := garden.EncodeSeedBody(body)
	if err != nil {
		return store.DocumentCommit{}, err
	}
	write := store.DocumentWrite{Schema: schema, ID: id, Body: encoded}
	if planting {
		absent := docstore.ExpectAbsent
		write.Expected = &absent
	}
	return store.DocumentCommit{Write: write, Fact: documentChangedFact(garden.Namespace, garden.CollectionSeedBodies, id, false)}, nil
}

func seedBodyCommitDoc(schema docstore.CollectionSchema, id string, doc attndoc.Doc, planting bool) (store.DocumentCommit, garden.SeedBody, error) {
	encoded, sb, err := garden.EncodeSeedBodyDoc(doc)
	if err != nil {
		return store.DocumentCommit{}, garden.SeedBody{}, err
	}
	write := store.DocumentWrite{Schema: schema, ID: id, Body: encoded}
	if planting {
		absent := docstore.ExpectAbsent
		write.Expected = &absent
	}
	return store.DocumentCommit{Write: write, Fact: documentChangedFact(garden.Namespace, garden.CollectionSeedBodies, id, false)}, sb, nil
}

func seedBodyCommitCanonical(schema docstore.CollectionSchema, id string, doc attndoc.Doc, canonical []byte) (store.DocumentCommit, garden.SeedBody, error) {
	encoded, sb, err := garden.EncodeSeedBodyCanonical(doc, canonical)
	if err != nil {
		return store.DocumentCommit{}, garden.SeedBody{}, err
	}
	return store.DocumentCommit{
		Write: store.DocumentWrite{Schema: schema, ID: id, Body: encoded},
		Fact:  documentChangedFact(garden.Namespace, garden.CollectionSeedBodies, id, false),
	}, sb, nil
}

func (d *Daemon) adoptInlineSeedBodies() error {
	if d.store == nil {
		return nil
	}
	pausepoint.At(pausepoint.SeedBodiesAdopting)
	seedSchema, err := d.seedsCollection()
	if err != nil {
		return err
	}
	inline, err := d.store.ReadInlineSeedBodies(*seedSchema)
	if err != nil {
		return err
	}
	for _, found := range inline {
		if err := d.adoptInlineSeedBody(*seedSchema, found); err != nil {
			return fmt.Errorf("seed %s holds a body written by an older attn build that could not be moved: %w", found.ID, err)
		}
	}
	if len(inline) > 0 {
		d.logf("garden: adopted %d seed bodies written by an older attn build", len(inline))
	}
	return nil
}

func (d *Daemon) adoptInlineSeedBody(seedSchema docstore.CollectionSchema, inline store.InlineSeedBody) error {
	currentSB, err := d.readSeedBodyDoc(inline.ID)
	if err != nil {
		return err
	}
	current := currentSB.Body
	latest, err := d.latestSeedBodyVersion(inline.ID)
	if err != nil {
		return err
	}
	if inline.Body != current && (current != "" || latest.Version > 0) {
		_, err := d.commitSeedBodyEdit(&seedEditRequest{
			SeedID: inline.ID, Body: inline.Body, BaseBodySHA256: currentSB.SHA256(),
			Note: protocol.Ptr("written by an older attn build, which could not see the previous text; that text stays in the previous body version"),
		}, who.Attn())
		return err
	}
	seed, doc, err := d.readSeed(inline.ID)
	if err != nil {
		return err
	}
	seedBody, err := seed.Encode()
	if err != nil {
		return err
	}
	commits := []store.DocumentCommit{
		{Write: store.DocumentWrite{Schema: seedSchema, ID: seed.ID, Body: seedBody, Expected: &doc.Rev}, Fact: documentChangedFact(garden.Namespace, garden.CollectionSeeds, seed.ID, false)},
	}
	if inline.Body != current {
		bodySchema, err := d.seedBodiesCollection()
		if err != nil {
			return err
		}
		bodyCommit, err := seedBodyCommit(*bodySchema, seed.ID, inline.Body, false)
		if err != nil {
			return err
		}
		commits = append(commits, bodyCommit)
	}
	_, _, err = d.store.CommitDocumentWritesWithEvents(commits, nil, d.gardenTime())
	if err != nil {
		return err
	}
	d.announceCommitted()
	return nil
}

func (d *Daemon) readSeedBody(id string) (string, error) {
	schema, err := d.seedBodiesCollection()
	if err != nil {
		return "", err
	}
	doc, found, err := d.store.GetDocument(*schema, id)
	if err != nil || !found {
		return "", err
	}
	return garden.DecodeSeedBody(doc.Body)
}

func (d *Daemon) readSeedBodyDoc(id string) (garden.SeedBody, error) {
	sb, _, err := d.readSeedBodyDocWithRev(id)
	return sb, err
}

func (d *Daemon) readSeedBodyDocWithRev(id string) (garden.SeedBody, int64, error) {
	schema, err := d.seedBodiesCollection()
	if err != nil {
		return garden.SeedBody{}, 0, err
	}
	doc, found, err := d.store.GetDocument(*schema, id)
	if err != nil {
		return garden.SeedBody{}, 0, err
	}
	if !found {
		return garden.SeedBody{}, docstore.ExpectAbsent, nil
	}
	sb, err := garden.DecodeSeedBodyDoc(doc.Body)
	if err != nil {
		return garden.SeedBody{}, 0, err
	}
	return sb, doc.Rev, nil
}

func (d *Daemon) withSeedBodies(seeds []protocol.Seed) []protocol.Seed {
	out := slices.Clone(seeds)
	schema, err := d.seedBodiesCollection()
	if err != nil {
		d.logf("garden: reading seed bodies: %v", err)
		return out
	}
	ids := make([]string, len(out))
	for i, seed := range out {
		ids[i] = seed.ID
	}
	docs, err := d.store.ReadDocumentsByID(*schema, ids)
	if err != nil {
		d.logf("garden: reading %d seed bodies: %v", len(ids), err)
		return out
	}
	for i := range out {
		doc, found := docs[out[i].ID]
		if !found {
			continue
		}
		body, rawDoc, err := garden.DecodeSeedBodyRaw(doc.Body)
		if err != nil {
			d.logf("garden: seed %s has an unreadable body document: %v", out[i].ID, err)
			continue
		}
		out[i].Body = body
		if len(rawDoc) > 0 {
			out[i].BodyDocJson = protocol.Ptr(string(rawDoc))
		}
	}
	return out
}

func (d *Daemon) matchSeedText(words []string) ([]docstore.TextMatch, error) {
	titles, err := d.store.MatchText(garden.SeedsSchema(), words, "")
	if err != nil {
		return nil, err
	}
	bodies, err := d.store.MatchText(garden.SeedBodiesSchema(), words, "")
	if err != nil {
		return nil, err
	}
	return garden.JoinSeedText(titles, bodies, len(words)), nil
}

func (d *Daemon) latestSeedBodyVersion(id string) (garden.BodyVersion, error) {
	read, _, err := d.runDocQuery(docstore.Query{
		Namespace: garden.Namespace, Collection: garden.CollectionBodyVersions,
		Filters: []docstore.Filter{{Field: "seed", Op: docstore.OpEq, Value: id}},
		Sort:    &docstore.Sort{Field: "version", Desc: true}, Limit: 1,
	})
	if err != nil || len(read.Documents) == 0 {
		return garden.BodyVersion{}, err
	}
	return garden.DecodeBodyVersion(read.Documents[0].Body)
}

func (d *Daemon) rollbackSeedBody(msg *seedRollbackRequest, by who.Actor) (*protocol.SeedRollbackResult, error) {
	seed, _, err := d.readSeed(msg.SeedID)
	if err != nil {
		return nil, err
	}
	latest, err := d.latestSeedBodyVersion(seed.ID)
	if err != nil {
		return nil, err
	}
	if latest.Version == 0 {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "%s has no body edits to roll back", seed.ID)
	}
	currentSB, err := d.readSeedBodyDoc(seed.ID)
	if err != nil {
		return nil, err
	}
	version := latest.Version - 1
	if !garden.SameSeedBody(currentSB, latest) {
		version = latest.Version
	}
	if msg.Version != nil {
		version = *msg.Version
	}
	schema, err := d.bodyVersionsCollection()
	if err != nil {
		return nil, err
	}
	target := garden.BodyVersion{Seed: seed.ID, Version: version}
	doc, found, err := d.store.GetDocument(*schema, target.ID())
	if err != nil {
		return nil, err
	}
	if !found {
		return nil, protocol.Refuse(protocol.RefusalNotFound, "%s has no body v%d; available versions: v1 through v%d", seed.ID, version, latest.Version)
	}
	target, err = garden.DecodeBodyVersion(doc.Body)
	if err != nil {
		return nil, err
	}
	pausepoint.At(pausepoint.SeedRollbackRead)
	req := &seedEditRequest{
		SeedID:          seed.ID,
		Body:            target.Body,
		BaseBodySHA256:  currentSB.SHA256(),
		SourceSessionID: msg.SourceSessionID,
		Note:            protocol.Ptr(fmt.Sprintf("rollback to v%d", version)),
	}
	if len(target.Doc) > 0 && string(target.Doc) != "null" {
		parsed := attndoc.ParseTolerant(target.Doc)
		if !parsed.RawFallback {
			restored := parsed.Doc
			req.Doc = &restored
		}
	}
	edit, err := d.applySeedBodyEdit(req, by)
	if err != nil {
		var conflict seedBodyConflictError
		if errors.As(err, &conflict) {
			if msg.Version != nil {
				return nil, protocol.Refuse(protocol.RefusalConflict, "%v; run {attn seed rollback %s %d} again", err, seed.ID, *msg.Version)
			}
			return nil, protocol.Refuse(protocol.RefusalConflict, "%v; run {attn seed rollback %s} again", err, seed.ID)
		}
		return nil, err
	}
	preHash := seedBackingHash(currentSB)
	var targetDoc attndoc.Doc
	if req.Doc != nil {
		targetDoc = *req.Doc
	} else {
		targetDoc = seedBackingDoc(garden.SeedBody{Body: target.Body})
	}
	rollbackOps := attndoc.PlanDocDiff(seedBackingDoc(currentSB), targetDoc)
	d.syncOpenSeedBlockDoc(seed.ProfileID, seed.ID, preHash, rollbackOps, targetDoc, livedoc.Author{Kind: livedoc.AuthorUser}, fmt.Sprintf("rollback to v%d", version))
	return &protocol.SeedRollbackResult{
		Seed: edit.Seed, BodyVersion: edit.BodyVersion, PreviousBytes: edit.PreviousBytes,
		NewBytes: edit.NewBytes, RestoredVersion: version, Stamp: edit.Stamp,
	}, nil
}

func (d *Daemon) applySeedBodyEdit(msg *seedEditRequest, by who.Actor) (*protocol.SeedEditResult, error) {
	if msg.Doc != nil {
		if err := garden.ValidateBodyEditDoc(*msg.Doc); err != nil {
			return nil, err
		}
	} else {
		if err := garden.ValidateBodyEdit(msg.Body); err != nil {
			return nil, err
		}
	}
	var result *protocol.SeedEditResult
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(_ foregroundCleanupProtection) error {
		var err error
		result, err = d.commitSeedBodyEdit(msg, by)
		return err
	})
	return result, err
}

func (d *Daemon) commitSeedBodyEdit(msg *seedEditRequest, by who.Actor) (*protocol.SeedEditResult, error) {
	seedSchema, err := d.seedsCollection()
	if err != nil {
		return nil, err
	}
	versionSchema, err := d.bodyVersionsCollection()
	if err != nil {
		return nil, err
	}
	bodySchema, err := d.seedBodiesCollection()
	if err != nil {
		return nil, err
	}
	const attempts = 3
	for range attempts {
		seed, doc, err := d.readSeed(msg.SeedID)
		if err != nil {
			return nil, err
		}
		currentSB, bodyRev, err := d.readSeedBodyDocWithRev(seed.ID)
		if err != nil {
			return nil, err
		}
		if msg.BaseBodySHA256 != currentSB.SHA256() {
			return nil, seedBodyConflictError(fmt.Sprintf("%s's body changed before it could be saved", seed.ID))
		}
		var (
			bodyCommit store.DocumentCommit
			nextBody   string
			nextDocRaw json.RawMessage
			nextStamp  string
		)
		if msg.Doc != nil {
			var nextSB garden.SeedBody
			bodyCommit, nextSB, err = seedBodyCommitDoc(*bodySchema, seed.ID, *msg.Doc, false)
			if err != nil {
				return nil, err
			}
			nextBody = nextSB.Body
			nextDocRaw = json.RawMessage(nextSB.DocJSON)
			nextStamp = nextSB.SHA256()
		} else {
			bodyCommit, err = seedBodyCommit(*bodySchema, seed.ID, msg.Body, false)
			if err != nil {
				return nil, err
			}
			nextBody = msg.Body
			nextStamp = garden.BodySHA256(msg.Body)
		}
		expectedBodyRev := bodyRev
		bodyCommit.Write.Expected = &expectedBodyRev

		latest, err := d.latestSeedBodyVersion(seed.ID)
		if err != nil {
			return nil, err
		}
		versions := []garden.BodyVersion{}
		if latest.Version == 0 || ((currentSB.Body != "" || currentSB.HasDoc()) && !garden.SameSeedBody(currentSB, latest)) {
			latest = garden.BodyVersion{
				Seed:    seed.ID,
				Version: latest.Version + 1,
				Body:    currentSB.Body,
				Doc:     json.RawMessage(slices.Clone(currentSB.DocJSON)),
			}
			versions = append(versions, latest)
		}
		version := garden.BodyVersion{
			Seed:    seed.ID,
			Version: latest.Version + 1,
			Body:    nextBody,
			Doc:     nextDocRaw,
		}
		versions = append(versions, version)
		previousBytes := len(currentSB.Body)
		seedBody, err := seed.Encode()
		if err != nil {
			return nil, err
		}
		author := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
		detail := fmt.Sprintf("body v%d: %d → %d bytes", version.Version, previousBytes, len(nextBody))
		if text := strings.Join(strings.Fields(protocol.Deref(msg.Note)), " "); text != "" {
			detail += " — " + text
		}
		edited, err := seedEvents.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().BodyEdited, seed.ID, seedEvents.CausePayload{CausedBySessionID: author, CausedBy: by.String()})
		if err != nil {
			return nil, err
		}
		log, err := d.seedChangeLog(seedChange{
			author: by, cause: author,
			events: []seedEvent{{occurrence: edited, detail: detail}},
		})
		if err != nil {
			return nil, err
		}
		absent := docstore.ExpectAbsent
		commits := append([]store.DocumentCommit{
			{Write: store.DocumentWrite{Schema: *seedSchema, ID: seed.ID, Body: seedBody, Expected: &doc.Rev}, Fact: documentChangedFact(garden.Namespace, garden.CollectionSeeds, seed.ID, false)},
		}, log.commits...)
		commits = append(commits, bodyCommit)
		for _, saved := range versions {
			body, err := saved.Encode()
			if err != nil {
				return nil, err
			}
			commits = append(commits, store.DocumentCommit{
				Write: store.DocumentWrite{Schema: *versionSchema, ID: saved.ID(), Body: body, Expected: &absent},
				Fact:  documentChangedFact(garden.Namespace, garden.CollectionBodyVersions, saved.ID(), false),
			})
		}
		now := d.gardenTime()
		written, eventSeqs, err := d.store.CommitDocumentWritesWithEvents(commits, log.events, now)
		if docstore.IsConflict(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		d.closeSeedBodyCoalesce(seed.ID)
		d.announceGardenCommit(eventSeqs)
		doc.Body, doc.Rev, doc.UpdatedAt = seedBody, written[0].Rev, now
		return &protocol.SeedEditResult{
			Seed: d.seedWire(seed, doc), BodyVersion: version.Version,
			PreviousBytes: previousBytes, NewBytes: len(nextBody),
			Stamp: protocol.Ptr(nextStamp),
		}, nil
	}
	return nil, seedBodyConflictError(fmt.Sprintf("%s changed during all %d attempts to edit it", msg.SeedID, attempts))
}

func (d *Daemon) commitSeedInlineDocEdit(seedID string, nextDoc attndoc.Doc, nextCanonical []byte, expectedBackingHash string, by who.Actor) error {
	seedSchema, err := d.seedsCollection()
	if err != nil {
		return err
	}
	versionSchema, err := d.bodyVersionsCollection()
	if err != nil {
		return err
	}
	bodySchema, err := d.seedBodiesCollection()
	if err != nil {
		return err
	}
	bodyCommit, nextSB, err := seedBodyCommitCanonical(*bodySchema, seedID, nextDoc, nextCanonical)
	if err != nil {
		return err
	}
	if err := garden.ValidateBody(nextSB.Body); err != nil {
		return err
	}
	const attempts = 3
	for range attempts {
		seed, doc, err := d.readSeed(seedID)
		if err != nil {
			return err
		}
		currentSB, bodyRev, err := d.readSeedBodyDocWithRev(seed.ID)
		if err != nil {
			return err
		}
		if expectedBackingHash != "" && seedBackingHash(currentSB) != expectedBackingHash {
			return seedBodyConflictError(fmt.Sprintf("%s's body changed before it could be saved", seed.ID))
		}
		attemptBodyCommit := bodyCommit
		expectedBodyRev := bodyRev
		attemptBodyCommit.Write.Expected = &expectedBodyRev
		latest, err := d.latestSeedBodyVersion(seed.ID)
		if err != nil {
			return err
		}
		now := d.gardenTime()

		win, hasWin := d.home.seedBodyCoalesce.get(seed.ID)
		if hasWin && win.version == latest.Version && win.version > 0 && now.Sub(win.lastEditAt) <= seedBodyCoalesceIdleWindow {
			verID := garden.BodyVersion{Seed: seed.ID, Version: win.version}.ID()
			verDoc, found, err := d.store.GetDocument(*versionSchema, verID)
			if err != nil {
				return err
			}
			if found {
				updatedVer := garden.BodyVersion{
					Seed:    seed.ID,
					Version: win.version,
					Body:    nextSB.Body,
					Doc:     json.RawMessage(nextSB.DocJSON),
				}
				verBytes, err := updatedVer.Encode()
				if err != nil {
					return err
				}
				commits := []store.DocumentCommit{
					attemptBodyCommit,
					{Write: store.DocumentWrite{Schema: *versionSchema, ID: verID, Body: verBytes, Expected: &verDoc.Rev}, Fact: documentChangedFact(garden.Namespace, garden.CollectionBodyVersions, verID, false)},
				}
				_, _, err = d.store.CommitDocumentWritesWithEvents(commits, nil, now)
				if docstore.IsConflict(err) {
					continue
				}
				if err != nil {
					return err
				}
				d.home.seedBodyCoalesce.record(seed.ID, win.version, now)
				d.announceCommitted()
				return nil
			}
		}

		seedBody, err := seed.Encode()
		if err != nil {
			return err
		}
		versions := []garden.BodyVersion{}
		if latest.Version == 0 || ((currentSB.Body != "" || currentSB.HasDoc()) && !garden.SameSeedBody(currentSB, latest)) {
			latest = garden.BodyVersion{
				Seed:    seed.ID,
				Version: latest.Version + 1,
				Body:    currentSB.Body,
				Doc:     json.RawMessage(slices.Clone(currentSB.DocJSON)),
			}
			versions = append(versions, latest)
		}
		version := garden.BodyVersion{
			Seed:    seed.ID,
			Version: latest.Version + 1,
			Body:    nextSB.Body,
			Doc:     json.RawMessage(nextSB.DocJSON),
		}
		versions = append(versions, version)
		detail := fmt.Sprintf("body v%d: %d → %d bytes — inline edit", version.Version, len(currentSB.Body), len(nextSB.Body))
		edited, err := seedEvents.Occur(gardenSeedEventModel(), gardenSeedEventVocabulary().BodyEdited, seed.ID, seedEvents.CausePayload{CausedBy: by.String()})
		if err != nil {
			return err
		}
		log, err := d.seedChangeLog(seedChange{
			author: by,
			events: []seedEvent{{occurrence: edited, detail: detail}},
		})
		if err != nil {
			return err
		}
		absent := docstore.ExpectAbsent
		commits := append([]store.DocumentCommit{
			{Write: store.DocumentWrite{Schema: *seedSchema, ID: seed.ID, Body: seedBody, Expected: &doc.Rev}, Fact: documentChangedFact(garden.Namespace, garden.CollectionSeeds, seed.ID, false)},
		}, log.commits...)
		commits = append(commits, attemptBodyCommit)
		for _, saved := range versions {
			body, err := saved.Encode()
			if err != nil {
				return err
			}
			commits = append(commits, store.DocumentCommit{
				Write: store.DocumentWrite{Schema: *versionSchema, ID: saved.ID(), Body: body, Expected: &absent},
				Fact:  documentChangedFact(garden.Namespace, garden.CollectionBodyVersions, saved.ID(), false),
			})
		}
		_, eventSeqs, err := d.store.CommitDocumentWritesWithEvents(commits, log.events, now)
		if docstore.IsConflict(err) {
			continue
		}
		if err != nil {
			return err
		}
		d.home.seedBodyCoalesce.record(seed.ID, version.Version, now)
		d.announceGardenCommit(eventSeqs)
		return nil
	}
	return seedBodyConflictError(fmt.Sprintf("%s changed during all %d attempts to edit it", seedID, attempts))
}
