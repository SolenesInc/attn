package daemon

import (
	"cmp"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/who"

	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) plantDelegatedBriefProtected(protection foregroundCleanupProtection, msg *resolvedDelegationLaunch) error {
	if msg.Assignment.Kind != protocol.DelegateAssignmentKindNew {
		return nil
	}
	seedID := strings.TrimSpace(protocol.Deref(msg.Plot))
	if seedID == "" {
		return fmt.Errorf("new delegation seed identity was not reserved")
	}
	schema, err := d.seedsCollection()
	if err != nil {
		return err
	}
	if _, planted, err := d.store.GetDocument(*schema, seedID); err != nil || planted {
		return err
	}
	title := cmp.Or(strings.TrimSpace(msg.SeedTitle), "delegated work")
	brief := strings.TrimSpace(protocol.Deref(msg.Brief))
	if err := garden.ValidatePlant(title, brief); err != nil {
		return err
	}
	seed := garden.Seed{ProfileID: protocol.Deref(msg.ProfileID), ID: seedID, Title: title, Status: garden.StatusPlanted, StepSlug: garden.StepSlug(title), Planter: msg.By, Edges: []garden.Edge{}, Vars: []garden.Var{}}
	if parent := strings.TrimSpace(msg.ParentSeedID); parent != "" {
		seed.Edges = append(seed.Edges, garden.Edge{Kind: garden.EdgePartOf, To: parent})
	} else if d.on(setting.GardenV2Enabled) {
		profileID, err := d.seedBirthProfile(seed)
		if err != nil {
			return err
		}
		beds, _, _, _ := d.bedsInProfile(profileID)
		repo := cmp.Or(strings.TrimSpace(msg.Inspection.MainRepo), strings.TrimSpace(msg.Inspection.Cwd))
		if bed, ok := d.matchBedForRepo(beds, d.executionPlace(garden.Execution{Machine: msg.Host}).normalize(repo)); ok {
			seed.BedID = bed.ID
		}
	}
	_, err = d.plantSeedProtected(protection, *schema, seed, brief)
	return err
}

func (d *Daemon) watchDelegatedSeed(msg *resolvedDelegationLaunch) error {
	dispatcher, ok := d.delegationDispatcher(protocol.Deref(msg.SourceSessionID), msg.By).Party()
	seedID := strings.TrimSpace(protocol.Deref(msg.Plot))
	if msg.Handover != nil {
		seedID = strings.TrimSpace(msg.Handover.SeedID)
	}
	if !ok || seedID == "" {
		return nil
	}
	d.lockGardenRoles()
	defer d.unlockGardenRoles()
	_, err := d.store.SetGardenSeedWatch(dispatcher, seedID, true, d.gardenTime())
	return err
}

func (d *Daemon) tendDelegatedSeedProtected(_ foregroundCleanupProtection, operationID string, sessionID protocol.SessionID, plannerSessionID protocol.SessionID, by who.Actor, seedID string, observed garden.Execution, fromChief bool, profileID string) (string, error) {
	if dispatch, found := d.gardenDispatch(sessionID); found && activeDispatchCrown(dispatch) != "" {
		bound := activeDispatchCrown(dispatch)
		if err := d.requireSeedInProfile(bound, profileID, false); err != nil {
			return "", err
		}
		if strings.TrimSpace(dispatch.OperationID) == strings.TrimSpace(operationID) || operationID == "" {
			return bound, nil
		}
		return "", fmt.Errorf("session %s is already bound by another delegation operation", sessionID)
	}
	seedSchema, err := d.seedsCollection()
	if err != nil {
		return "", err
	}
	dispatchSchema, err := d.dispatchesCollection()
	if err != nil {
		return "", err
	}
	seed, doc, err := d.readSeed(seedID)
	if err != nil {
		return "", err
	}
	if garden.Closed(seed.Status) {
		return "", fmt.Errorf("%s is %s; replant it before delegating", seed.ID, seed.Status)
	}
	if d.seedClaimHolds(seed) {
		return "", fmt.Errorf("seed %s is claimed by %s; use --handover to transfer it", seed.ID, d.partyName(seed.Tender))
	}
	seedExpected := doc.Rev
	var profileErr error
	seed.ProfileID, profileErr = d.seedBirthProfile(seed)
	if profileErr != nil {
		return "", profileErr
	}
	before := seed
	outcome, err := garden.Transition(seed, garden.VerbTend, garden.Ask{Actor: who.Session(sessionID).Actor(), Claimant: who.Session(sessionID)}, gardenStanding{daemon: d, profileID: seed.ProfileID, releasesSessions: true}, nil)
	if err != nil {
		return "", err
	}
	seed = outcome.Seed
	if seed.Status != before.Status {
		seed.StateChangedAt = formatGardenTime(d.gardenTime())
	}
	seed.LastExecutionID = sessionID
	seedBody, err := seed.Encode()
	if err != nil {
		return "", err
	}
	dispatch := observed
	dispatch.PriorClaim = garden.PriorClaimOf(before)
	dispatch.Crown = seed.ID
	dispatch.Dispatcher = d.delegationDispatcher(plannerSessionID, by)
	dispatch.FromChief = fromChief
	dispatch.OperationID = strings.TrimSpace(operationID)
	dispatchBody, err := dispatch.Encode()
	if err != nil {
		return "", err
	}
	dispatchExpected := docstore.ExpectAbsent
	commits := []store.DocumentCommit{
		{Write: store.DocumentWrite{Schema: *seedSchema, ID: seed.ID, Body: seedBody, Expected: &seedExpected}, Fact: documentChangedFact(garden.Namespace, garden.CollectionSeeds, seed.ID, false)},
		{Write: store.DocumentWrite{Schema: *dispatchSchema, ID: string(sessionID), Body: dispatchBody, Expected: &dispatchExpected}, Fact: documentChangedFact(garden.Namespace, garden.CollectionDispatches, string(sessionID), false)},
	}
	tended, err := gardenSeedLifecycleOccurrence(garden.VerbTend, seed.ID, seedCause{session: plannerSessionID, by: by, notifiedSession: sessionID, directlyNotified: who.Session(sessionID)})
	if err != nil {
		return "", err
	}
	change := seedChange{
		author: by, cause: plannerSessionID,
		events: []seedEvent{{occurrence: tended, detail: "delegated to " + string(sessionID)}},
	}
	log, err := d.seedChangeLog(change)
	if err != nil {
		return "", err
	}
	commits = append(commits, log.commits...)
	d.lockGardenRoles()
	written, eventSeqs, err := d.store.CommitGardenDispatchWritesWithEvents(
		commits, seed.ID, who.Session(sessionID), delegationWatches(seed.ID, who.Session(sessionID), dispatch.Dispatcher), log.events, d.gardenTime(),
	)
	if err == nil {
		err = d.discardAllIneligibleGardenSeedBellsLocked()
	}
	d.unlockGardenRoles()
	if err != nil {
		var conflict *docstore.ConflictError
		if errors.As(err, &conflict) {
			return "", fmt.Errorf("seed or dispatch changed while binding delegation: %w", err)
		}
		return "", err
	}
	for i, commit := range commits {
		d.announceCommittedWrite(commit.Fact, written[i].Seq)
	}
	announceGardenSeedEvents(d, eventSeqs)
	d.queueConversationKeepIfReferenceMoved(before, seed)
	d.rememberDispatchProjection(sessionID, dispatch, written[1].Rev)
	return seed.ID, nil
}

func delegationWatches(seedID string, delegate who.Party, dispatcher who.Actor) []store.SeedWatch {
	watches := []store.SeedWatch{{Watcher: delegate, SeedID: seedID}}
	if party, ok := dispatcher.Party(); ok {
		watches = append(watches, store.SeedWatch{Watcher: party, SeedID: seedID})
	}
	return watches
}

func (d *Daemon) restoreClaimOfDroppedDelegate(sessionID protocol.SessionID) error {
	if sessionID == "" || d.store.Get(sessionID) != nil {
		return nil
	}
	dispatch, dispatchDoc, found, err := d.gardenDispatchDocument(sessionID)
	if err != nil || !found || dispatch.PriorClaim == nil || activeDispatchCrown(dispatch) == "" {
		return err
	}
	seed, seedDoc, err := d.readSeed(dispatch.Crown)
	if err != nil {
		return err
	}
	prior := *dispatch.PriorClaim
	if seed.Tender != who.Session(sessionID) || seed.LastExecutionID != sessionID {
		return fmt.Errorf("%s changed after %s's tend, so its claim stays as it is", seed.ID, sessionID)
	}
	seedSchema, err := d.seedsCollection()
	if err != nil {
		return err
	}
	dispatchSchema, err := d.dispatchesCollection()
	if err != nil {
		return err
	}
	var commits []store.DocumentCommit
	write := func(schema *docstore.CollectionSchema, id string, doc interface{ Encode() ([]byte, error) }, expected int64) error {
		body, err := doc.Encode()
		if err != nil {
			return err
		}
		commits = append(commits, store.DocumentCommit{
			Write: store.DocumentWrite{Schema: *schema, ID: id, Body: body, Expected: &expected},
			Fact:  documentChangedFact(garden.Namespace, schema.Collection, id, false),
		})
		return nil
	}
	restored := prior.Restore(seed)
	dispatched := dispatch
	dispatched.Crown, dispatched.PriorClaim = "", nil
	if err := write(seedSchema, seed.ID, restored, seedDoc.Rev); err != nil {
		return err
	}
	if err := write(dispatchSchema, string(sessionID), dispatched, dispatchDoc.Rev); err != nil {
		return err
	}
	previous := protocol.TrimID(prior.LastExecutionID)
	var superseded garden.Execution
	supersededFound := false
	if previous != "" && previous != sessionID {
		var supersededDoc docstore.Document
		superseded, supersededDoc, supersededFound, err = d.gardenDispatchDocument(previous)
		if err != nil {
			return err
		}
		supersededFound = supersededFound && superseded.SupersededBy == sessionID
		if supersededFound {
			superseded.SupersededBy = ""
			if err := write(dispatchSchema, string(previous), superseded, supersededDoc.Rev); err != nil {
				return err
			}
		}
	}
	written, _, err := d.store.CommitDocumentWritesWithEvents(commits, nil, d.gardenTime())
	if err != nil {
		return fmt.Errorf("put back the claim on %s: %w", seed.ID, err)
	}
	for i, commit := range commits {
		d.announceCommittedWrite(commit.Fact, written[i].Seq)
	}
	d.queueConversationKeepIfReferenceMoved(seed, restored)
	d.rememberDispatchProjection(sessionID, dispatched, written[1].Rev)
	if supersededFound {
		d.rememberDispatchProjection(previous, superseded, written[2].Rev)
	}
	return nil
}
