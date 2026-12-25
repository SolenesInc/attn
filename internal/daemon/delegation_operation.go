package daemon

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/delegationprefs"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

type acceptedDelegationRequest struct {
	protocol.DelegateMessage
	delegationTarget
}

type delegationTarget struct {
	Host       string                    `json:"resolved_host"`
	Cwd        string                    `json:"resolved_cwd"`
	Repository string                    `json:"resolved_repository,omitempty"`
	Pinned     bool                      `json:"pinned,omitempty"`
	Route      *protocol.DelegationRoute `json:"route,omitempty"`
	By         who.Actor                 `json:"resolved_by"`
}

func (d *Daemon) startDelegation(ctx context.Context, msg *protocol.DelegateMessage, by who.Actor) (*protocol.DelegationOperation, error) {
	return d.startDelegationForeground(ctx, msg, by)
}

func (d *Daemon) startDelegationForeground(ctx context.Context, msg *protocol.DelegateMessage, by who.Actor) (*protocol.DelegationOperation, error) {
	requestID := strings.TrimSpace(msg.RequestID)
	if requestID == "" {
		requestID = uuid.NewString()
	}
	if strings.HasPrefix(requestID, "op-") {
		return nil, fmt.Errorf("request_id uses reserved operation prefix op-")
	}
	msg.RequestID = requestID
	msg.Cmd = protocol.CmdDelegate
	if protocol.TrimID(protocol.Deref(msg.SourceSessionID)) == "" {
		msg.SourceSessionID = nil
	}
	if err := validateDelegateRequestShape(msg); err != nil {
		return nil, err
	}
	if msg.Repo != nil {
		if err := d.requireRepositoryResolver(); err != nil {
			return nil, err
		}
	}
	if filepath.IsAbs(msg.Cwd) || namesHome(msg.Cwd) || msg.Repo != nil {
		msg.CwdBase = nil
	}
	profile, err := d.resolveGardenProfile(protocol.Deref(msg.SourceSessionID), protocol.Deref(msg.ProfileID), "")
	if err != nil {
		return nil, err
	}
	msg.ProfileID = protocol.Ptr(profile.ID)
	if ref := protocol.Deref(msg.Assignment.SeedID); ref != "" {
		seedID, err := d.resolveSeedRef(ref, profile.ID)
		if err != nil {
			return nil, err
		}
		if err := d.requireSeedInProfile(seedID, profile.ID, false); err != nil {
			return nil, err
		}
		msg.Assignment.SeedID = protocol.Ptr(seedID)
	}
	encoded, err := json.Marshal(msg)
	if err != nil {
		return nil, fmt.Errorf("encode delegation request: %w", err)
	}

	ps := d.profileStore(profile.ID)
	if existing, lookupErr := ps.DelegationOperation(requestID); lookupErr == nil && existing != nil {
		var saved protocol.DelegateMessage
		if err := json.Unmarshal([]byte(existing.RequestJSON), &saved); err != nil {
			return nil, err
		}
		if protocol.TrimID(protocol.Deref(saved.SourceSessionID)) == "" {
			saved.SourceSessionID = nil
		}
		if filepath.IsAbs(saved.Cwd) || namesHome(saved.Cwd) || saved.Repo != nil {
			saved.CwdBase = nil
		}
		normalized, err := json.Marshal(saved)
		if err != nil {
			return nil, err
		}
		if string(normalized) != string(encoded) {
			return nil, store.ErrDelegationRequestConflict
		}
		if existing.Operation.State == protocol.DelegationOperationStateAccepted || existing.Operation.State == protocol.DelegationOperationStatePreparing {
			operationID := existing.Operation.OperationID
			d.goDelegationOperation(operationID)
		}
		return &existing.Operation, nil
	} else if lookupErr != nil && !errors.Is(lookupErr, sql.ErrNoRows) {
		return nil, lookupErr
	}
	if ref := strings.TrimSpace(protocol.Deref(msg.Desktop)); ref != "" {
		sourceID := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
		if source := ps.GetSession(sourceID); source != nil || sourceID == "" {
			if _, _, err := d.delegationDestination(source, ref, protocol.Deref(msg.ProfileID)); err != nil {
				return nil, err
			}
		}
	}
	place, err := d.placeDelegation(ctx, msg)
	if err != nil {
		return nil, err
	}
	defer place.reservation.release()
	host, repository, pinned := place.host, place.repository, place.pinned
	resolved, err := d.resolveDelegationPreferences(msg, host)
	if err != nil {
		return nil, err
	}
	resolvedJSON := ""
	if resolved != nil {
		raw, err := json.Marshal(resolved)
		if err != nil {
			return nil, err
		}
		resolvedJSON = string(raw)
	}
	var chiefSessionID protocol.SessionID
	if d.isChiefOfStaffSession(protocol.Deref(msg.SourceSessionID)) {
		chiefSessionID = protocol.TrimID(protocol.Deref(msg.SourceSessionID))
	}
	seedID := ""
	parentSeedID := ""
	handoverSnapshot := store.DelegationHandoverSnapshot{}
	if msg.Assignment.Kind == protocol.DelegateAssignmentKindSeed {
		seedID = strings.TrimSpace(protocol.Deref(msg.Assignment.SeedID))
		if msg.Assignment.Handover != nil {
			seed, doc, err := d.readSeed(seedID)
			if err != nil {
				return nil, err
			}
			if garden.Closed(seed.Status) {
				return nil, fmt.Errorf("seed %s is %s; replant it before delegating", seedID, seed.Status)
			}
			handoverSnapshot = store.DelegationHandoverSnapshot{
				SeedRev: int(doc.Rev), Tender: seed.Tender,
			}
		}
	}
	if msg.Assignment.Kind == protocol.DelegateAssignmentKindNew {
		if sourceID := protocol.TrimID(protocol.Deref(msg.SourceSessionID)); sourceID != "" {
			parentSeedID, _ = d.gardenDispatchCrown(sourceID)
		}
	}
	target := delegationTarget{Host: host, By: by, Pinned: pinned, Route: place.route}
	var inspection protocol.CheckoutInspection
	if repository != "" {
		target.Repository = repository
	} else {
		callerHost := d.originPlace(ctx).ID()
		cwd := msg.Cwd
		if base := protocol.Deref(msg.CwdBase); base != "" && callerHost == host && !filepath.IsAbs(cwd) && !namesHome(cwd) {
			cwd = base + string(filepath.Separator) + cwd
		}
		if inspection, err = d.requireCheckout(host, cwd, msg.Checkout); err != nil {
			return nil, err
		}
		target.Cwd = inspection.Cwd
	}
	baseCommit := ""
	if target.Repository == "" && msg.Checkout != nil && msg.Checkout.Kind == protocol.DelegateCheckoutKindNewWorktree {
		if inspection.MainRepo == "" {
			return nil, fmt.Errorf("checkout flags are invalid outside Git: %s", inspection.Cwd)
		}
		base := strings.TrimSpace(protocol.Deref(msg.Checkout.From))
		baseCommit = checkoutCommit(inspection, base)
		if baseCommit == "" {
			return nil, fmt.Errorf("base ref %q is unavailable; fetch it explicitly or choose another ref", base)
		}
	}
	encoded, err = json.Marshal(acceptedDelegationRequest{DelegateMessage: *msg, delegationTarget: target})
	if err != nil {
		return nil, err
	}
	record, claimed, err := d.store.ClaimDelegationOperationWithHandoverSnapshot(requestID, "op-"+uuid.NewString(), protocol.SessionID(uuid.NewString()), chiefSessionID, seedID, string(encoded), resolvedJSON, baseCommit, parentSeedID, handoverSnapshot, d.clock.Wall())
	if err != nil {
		return nil, err
	}
	if claimed && place.cascade != "" {
		if err := ps.SetDelegationSessionRouting(record.Operation.OperationID, record.Operation.SessionID, place.cascade); err != nil {
			return nil, err
		}
	}
	if claimed || record.Operation.State == protocol.DelegationOperationStateAccepted || record.Operation.State == protocol.DelegationOperationStatePreparing {
		operationID := record.Operation.OperationID
		d.goDelegationOperation(operationID)
	}
	return &record.Operation, nil
}

func (d *Daemon) goDelegationOperation(id string) {
	homeCtx, active := d.home.Context()
	if !active {
		return
	}
	ctx, release := d.clock.HoldUnder(homeCtx)
	if !d.life.Go("runDelegationOperation", func() {
		defer release()
		d.runDelegationOperation(ctx, id)
	}) {
		release()
	}
}

func (d *Daemon) runDelegationOperation(homeCtx context.Context, id string) {
	if !d.beginDelegationRun(id) {
		return
	}
	defer d.endDelegationRun(id)
	select {
	case <-d.recoverySettledSignal():
	case <-homeCtx.Done():
		return
	}
	if homeCtx.Err() != nil {
		return
	}
	record, err := d.store.GetDelegationOperation(id)
	if err != nil {
		d.logf("delegate operation %s disappeared: %v", id, err)
		return
	}
	if record.Operation.State == protocol.DelegationOperationStateCompleted || record.Operation.State == protocol.DelegationOperationStateFailed {
		return
	}
	var target delegationTarget
	if err := json.Unmarshal([]byte(record.RequestJSON), &target); err != nil {
		d.finishDelegationFailure(homeCtx, id, err)
		return
	}
	if err := d.waitForDelegationHost(homeCtx, id, target.Host); err != nil {
		if homeCtx.Err() != nil {
			return
		}
		d.finishDelegationFailure(homeCtx, id, err)
		return
	}
	release, held := d.life.Hold("runDelegationOperation")
	if !held {
		return
	}
	defer release()
	_ = d.worktreeMaintenance.ProtectFromAutomaticCleanup(homeCtx, func(protection foregroundCleanupProtection) error {
		d.runDelegationOperationProtected(protection, record)
		return nil
	})
}

func (d *Daemon) waitForDelegationHost(homeCtx context.Context, id, host string) error {
	if d.machineFor(host).IsLocal() {
		return nil
	}
	name := host
	reported := false
	for {
		r := &d.home.outposts
		r.mu.Lock()
		if r.changed == nil {
			r.changed = make(chan struct{})
		}
		changed := r.changed
		r.mu.Unlock()
		rows, err := d.store.ListOutposts()
		if err != nil {
			return err
		}
		found := false
		for _, row := range rows {
			if row.ID == host {
				name, found = row.Name, true
				break
			}
		}
		if !found {
			return fmt.Errorf("delegation outpost %q was removed", name)
		}
		if _, _, err := d.outpostConn(host); err == nil {
			return nil
		}
		if !reported {
			if err := d.store.UpdateDelegationOperation(id, protocol.DelegationOperationStatePreparing,
				fmt.Sprintf("waiting for outpost %q to reconnect", name), "", "", "", nil, nil, d.clock.Wall()); err != nil {
				return err
			}
			reported = true
		}
		holdAgain := stepclock.LetGo(homeCtx)
		select {
		case <-homeCtx.Done():
		case <-changed:
		}
		holdAgain()
		if err := homeCtx.Err(); err != nil {
			return err
		}
	}
}

func (d *Daemon) runDelegationOperationProtected(protection foregroundCleanupProtection, record *store.DelegationOperationRecord) {
	ctx := protection.Context()
	id := record.Operation.OperationID
	_ = d.store.UpdateDelegationOperation(id, protocol.DelegationOperationStatePreparing,
		"validating delegation request", "", "", "", nil, nil, d.clock.Wall())
	var shape struct {
		Assignment json.RawMessage `json:"assignment"`
	}
	if err := json.Unmarshal([]byte(record.RequestJSON), &shape); err != nil {
		d.finishDelegationFailure(ctx, id, fmt.Errorf("decode accepted delegation request: %w", err))
		return
	}
	if len(shape.Assignment) == 0 || string(shape.Assignment) == "null" {
		existing := d.store.Get(record.Operation.SessionID)
		survives := false
		if existing != nil {
			var err error
			if survives, err = d.delegatedRuntimeSurvives(ctx, existing.ID); err != nil {
				d.finishDelegationFailure(ctx, id, fmt.Errorf("check the delegated session's runtime: %w", err))
				return
			}
		}
		if survives {
			result := d.completedDelegationResult(existing, record.WorktreeOwned)
			if seedID, ok := d.gardenDispatchCrown(existing.ID); ok {
				result.SeedID = seedID
			}
			d.persistDelegationTerminal(ctx, id, protocol.DelegationOperationStateCompleted, "reconciled legacy delegated session", existing.ProfileID, protocol.Deref(record.Operation.WorktreePath), result, nil)
			return
		}
		d.finishDelegationFailure(ctx, id, fmt.Errorf("%w; no live successor can prove the old implicit launch intent. Submit a new request with the known seed, cwd, and checkout", errLegacyDelegationRequest))
		return
	}
	var msg protocol.DelegateMessage
	if err := json.Unmarshal([]byte(record.RequestJSON), &msg); err != nil {
		d.finishDelegationFailure(ctx, id, fmt.Errorf("decode accepted delegation request: %w", err))
		return
	}
	var target delegationTarget
	if err := json.Unmarshal([]byte(record.RequestJSON), &target); err != nil {
		d.finishDelegationFailure(ctx, id, err)
		return
	}
	msg.Host = protocol.Ptr(target.Host)
	if target.Cwd != "" {
		msg.Cwd = target.Cwd
	}
	var placement *protocol.RepositoryPlacement
	if target.Repository != "" {
		placed, err := d.placeDelegationRepository(id, target, msg.Checkout)
		if err != nil {
			d.finishDelegationFailure(ctx, id, err)
			return
		}
		placement, msg.Cwd, msg.Repo = &placed, placed.Path, nil
	}
	var resolved *delegationprefs.Resolved
	if record.ResolvedPreferences != "" {
		if err := json.Unmarshal([]byte(record.ResolvedPreferences), &resolved); err != nil {
			d.finishDelegationFailure(ctx, id, fmt.Errorf("decode resolved preferences: %w", err))
			return
		}
	}
	runtime, err := d.resolveDelegateRuntimeWithHandoverSnapshot(
		&msg, protocol.Deref(record.Operation.SeedID), record.BaseCommit, record.HandoffNoteID,
		record.Operation.SessionID, protocol.Deref(record.Operation.WorktreePath),
		record.HandoverSeedRev, record.HandoverTender, id, record.ParentSeedID, d.delegationCaller(target, msg.SourceSessionID),
	)
	if err != nil {
		d.finishDelegationFailure(ctx, id, err)
		return
	}
	resolvedSeedID := strings.TrimSpace(protocol.Deref(runtime.Plot))
	if runtime.Handover != nil {
		resolvedSeedID = strings.TrimSpace(runtime.Handover.SeedID)
	}
	resolvedBranch, baseCommit := "", ""
	if runtime.Worktree != nil {
		resolvedBranch = strings.TrimSpace(runtime.Worktree.Branch)
		baseCommit = strings.TrimSpace(protocol.Deref(runtime.Worktree.StartingFrom))
	} else if runtime.Checkout != nil {
		resolvedBranch = strings.TrimSpace(runtime.Checkout.Branch)
	}
	handoffNoteID := ""
	if runtime.Handover != nil {
		handoffNoteID = strings.TrimSpace(protocol.Deref(runtime.Handover.NoteID))
	}
	if err := d.store.RecordDelegationResolution(id, resolvedSeedID, runtime.Cwd, resolvedBranch, baseCommit, handoffNoteID, d.clock.Wall()); err != nil {
		d.finishDelegationFailure(ctx, id, fmt.Errorf("record resolved delegation: %w", err))
		return
	}
	if err := d.plantDelegatedBriefProtected(protection, runtime); err != nil {
		d.finishDelegationFailure(ctx, id, fmt.Errorf("plant the delegation's seed: %w", err))
		return
	}
	crashpoint.At(crashAfterDelegatedSeedPlanted)
	if err := d.watchDelegatedSeed(runtime); err != nil {
		d.finishDelegationFailure(ctx, id, fmt.Errorf("watch the delegation's seed: %w", err))
		return
	}
	result, launchErr := d.delegateOperationProtected(protection, runtime, id, record.Operation.SessionID, protocol.Deref(record.Operation.WorktreePath), record.WorktreeOwned, record.WorktreeToken, record.ChiefSessionID, resolved)
	if errors.Is(launchErr, errDelegationInterrupted) {
		return
	}
	if launchErr != nil {
		d.finishDelegationFailure(ctx, id, launchErr)
		return
	}
	result.Repository = placement
	result.Routing = target.Route
	d.persistDelegationTerminal(ctx, id, protocol.DelegationOperationStateCompleted,
		"delegation ready", protocol.Deref(result.ProfileID), "", result, nil)
}

func (d *Daemon) placeDelegationRepository(id string, target delegationTarget, checkout *protocol.DelegateCheckout) (protocol.RepositoryPlacement, error) {
	identity, err := git.ParseIdentity(target.Repository)
	if err != nil {
		return protocol.RepositoryPlacement{}, err
	}
	want := repositoryWant{}
	if checkout != nil && checkout.Kind == protocol.DelegateCheckoutKindReuse {
		want.ReuseBranch = strings.TrimSpace(checkout.Branch)
	}
	report := func(progress string) {
		if err := d.store.UpdateDelegationOperation(id, protocol.DelegationOperationStatePreparing, progress, "", "", "", nil, nil, d.clock.Wall()); err != nil {
			d.logf("delegate operation %s progress: %v", id, err)
		}
	}
	found := foundRepository{Identity: identity, Scans: map[string]protocol.RepositoryScan{}}
	placement, err := d.placeRepository(d.life.Context(), found, target.Host, want, report)
	if err != nil {
		return placement, err
	}
	if target.Pinned {
		placement.PinnedTo = protocol.Ptr(d.repositoryMachineName(target.Host))
	}
	report(repositoryPlacementLine(placement, d.repositoryMachineName(placement.Host)))
	return placement, nil
}

func repositoryPlacementLine(placement protocol.RepositoryPlacement, machine string) string {
	line := fmt.Sprintf("repository %s: %s on %s, %s", placement.Identity, placement.Path, machine, placement.Rule)
	if placement.PinnedTo != nil {
		line += fmt.Sprintf(". It is pinned to %s", *placement.PinnedTo)
	}
	if len(placement.Others) > 0 {
		line += fmt.Sprintf(". Others: %s. Pass --cwd <path> to use another", strings.Join(placement.Others, ", "))
	}
	return line
}

func (d *Daemon) finishDelegationFailure(ctx context.Context, id string, err error) {
	if d.stopping() {
		d.logf("delegate operation %s stays pending across daemon stop: %v", id, err)
		return
	}
	d.reportDelegationFailure(id, err)
	d.persistDelegationTerminal(ctx, id, protocol.DelegationOperationStateFailed,
		"delegation failed", "", "", nil, err)
}

func (d *Daemon) reportDelegationFailure(id string, failure error) {
	record, err := d.store.GetDelegationOperation(id)
	if err != nil {
		d.logf("delegate operation %s failed; nobody is told: %v", id, err)
		return
	}
	var request protocol.DelegateMessage
	if err := json.Unmarshal([]byte(record.RequestJSON), &request); err != nil {
		d.logf("delegate operation %s failed; nobody is told: %v", id, err)
		return
	}
	replacedWords := ""
	if request.Assignment.Kind == protocol.DelegateAssignmentKindSeed {
		replacedWords = strings.TrimSpace(protocol.Deref(request.Authorization))
	}
	if err := d.restoreClaimOfDroppedDelegate(record.Operation.SessionID, replacedWords); err != nil {
		d.logf("delegate operation %s failed; %v", id, err)
	}
	if seedID := strings.TrimSpace(protocol.Deref(record.Operation.SeedID)); seedID != "" {
		if errors.As(failure, new(delegateExitedError)) {
			return
		}
		redelegate := "attn delegate --seed " + seedID
		if request.Assignment.Handover != nil {
			redelegate += " --handover"
		}
		text := prompts.RenderText("delegation", "failed-note", prompts.Values{"request_id": record.Operation.RequestID, "failure": failure.Error(), "redelegate": redelegate})
		_, err := d.appendSeedNote(seedID, text, who.Attn(), garden.NoteKindNote, nil, true, "")
		if err == nil {
			return
		}
		d.logf("delegate operation %s failed; noting it on %s: %v", id, seedID, err)
	}
	source := protocol.TrimID(protocol.Deref(request.SourceSessionID))
	if source == "" {
		return
	}
	text := prompts.RenderText("delegation", "failed", prompts.Values{"request_id": record.Operation.RequestID, "failure": failure.Error()})
	if _, err := d.sendToInbox(inbox.Item{ID: "delegation-failed/" + record.Operation.OperationID, To: who.ToSession(source), Kind: inbox.Notice, Source: "delegation", Text: text}); err != nil {
		d.logf("delegate operation %s failed; telling %s: %v", id, source, err)
	}
}

const DelegationRecordRetryTimer stepclock.Name = "delegation-record-retry"

func (d *Daemon) persistDelegationTerminal(ctx context.Context, id string, state protocol.DelegationOperationState, progress, profileID, worktreePath string, result *protocol.DelegateResult, operationErr error) {
	delay := 100 * time.Millisecond
	for {
		if err := d.store.UpdateDelegationOperation(id, state, progress, profileID, "", worktreePath, result, operationErr, d.clock.Wall()); err == nil {
			return
		} else {
			d.logf("persist terminal delegation operation %s: %v", id, err)
		}
		holdAgain := stepclock.LetGo(ctx)
		retry := d.clock.NewTimer(DelegationRecordRetryTimer, delay)
		select {
		case <-d.life.Done():
		case <-retry.C():
		}
		retry.Stop()
		holdAgain()
		if d.stopping() {
			return
		}
		if delay < 5*time.Second {
			delay *= 2
		}
	}
}

func (d *Daemon) beginDelegationRun(id string) bool {
	d.home.delegationMu.Lock()
	defer d.home.delegationMu.Unlock()
	if d.home.delegationRunning == nil {
		d.home.delegationRunning = make(map[string]bool)
	}
	if d.home.delegationRunning[id] {
		return false
	}
	d.home.delegationRunning[id] = true
	return true
}

func (d *Daemon) endDelegationRun(id string) {
	d.home.delegationMu.Lock()
	delete(d.home.delegationRunning, id)
	d.home.delegationMu.Unlock()
}

func delegationSettled(operation *protocol.DelegationOperation) bool {
	return operation.State != protocol.DelegationOperationStateAccepted && operation.State != protocol.DelegationOperationStatePreparing
}

func (d *Daemon) awaitDelegationSettled(profileID, id string, callerGone <-chan struct{}) (*protocol.DelegationOperation, error) {
	for {
		changed := d.store.DelegationOperationsChanged()
		operation, err := d.delegationOperation(profileID, id)
		if err != nil || delegationSettled(operation) {
			return operation, err
		}
		select {
		case <-changed:
		case <-callerGone:
			if d.stopping() {
				return nil, errDaemonStopping
			}
			return nil, errCallerGone
		case <-d.life.Done():
			return nil, errDaemonStopping
		}
	}
}

func (d *Daemon) delegationOperation(profileID, id string) (*protocol.DelegationOperation, error) {
	ps := d.profileStore(profileID)
	record, err := ps.DelegationOperation(strings.TrimSpace(id))
	if errors.Is(err, sql.ErrNoRows) || (err == nil && record == nil) {
		return nil, fmt.Errorf("delegation operation not found: %s", id)
	}
	if err != nil {
		return nil, err
	}
	operation := record.Operation
	facts := []string{operation.Progress}
	if session := ps.GetSession(operation.SessionID); session != nil {
		if d.sessionHasLiveWorker(session.ID) {
			facts = append(facts, "worker is running")
		} else {
			facts = append(facts, "worker is not running")
		}
	} else {
		facts = append(facts, "worker state is unknown")
	}
	if seedID := strings.TrimSpace(protocol.Deref(operation.SeedID)); seedID != "" {
		if seed, _, seedErr := d.readSeed(seedID); seedErr == nil {
			holder := "nobody"
			if !seed.Tender.IsZero() {
				holder = d.partyName(seed.Tender)
			}
			facts = append(facts, fmt.Sprintf("seed %s is held by %s", seedID, holder))
		} else {
			facts = append(facts, fmt.Sprintf("seed %s state is unknown", seedID))
		}
	}
	operation.Progress = strings.Join(facts, "; ")
	return &operation, nil
}

func (d *Daemon) scopedDelegationOperation(id string, sessionID protocol.SessionID, requested string, selected string) (*protocol.DelegationOperation, error) {
	profile, err := d.resolveGardenProfile(sessionID, requested, selected)
	if err != nil {
		return nil, err
	}
	if selected != "" && profile.ID != selected {
		app, err := d.store.GetProfile(selected)
		if err != nil {
			return nil, err
		}
		return nil, fmt.Errorf("source session belongs to profile %q; app belongs to profile %q", profile.Name, app.Name)
	}
	record, err := d.profileStore(profile.ID).DelegationOperation(strings.TrimSpace(id))
	if err != nil {
		return nil, err
	}
	if record == nil {
		return nil, fmt.Errorf("delegation %s belongs to another profile; caller belongs to profile %q", id, profile.Name)
	}
	var request protocol.DelegateMessage
	if err := json.Unmarshal([]byte(record.RequestJSON), &request); err != nil {
		return nil, err
	}
	ownerID := protocol.Deref(request.ProfileID)
	if ownerID != "" && ownerID != profile.ID {
		owner, err := d.store.GetProfile(ownerID)
		if err != nil {
			return nil, err
		}
		return nil, fmt.Errorf("delegation %s belongs to profile %q; caller belongs to profile %q", id, owner.Name, profile.Name)
	}
	if seedID := protocol.Deref(record.Operation.SeedID); seedID != "" {
		schema, err := d.seedsCollection()
		if err != nil {
			return nil, err
		}
		_, found, err := d.store.GetDocument(*schema, seedID)
		if err != nil {
			return nil, err
		}
		if found {
			if err := d.requireSeedInProfile(seedID, profile.ID, false); err != nil {
				return nil, err
			}
		}
	}
	return d.delegationOperation(profile.ID, id)
}

func (d *Daemon) resumePendingDelegations() {
	records, err := d.store.PendingDelegationOperations()
	if err != nil {
		d.logf("load pending delegation operations: %v", err)
		return
	}
	for i := range records {
		operationID := records[i].Operation.OperationID
		d.goDelegationOperation(operationID)
	}
}

func (d *Daemon) delegationStatus(msg *protocol.DelegateStatusMessage, selected string, callerGone <-chan struct{}) (*protocol.DelegationOperation, error) {
	seen := strings.TrimSpace(protocol.Deref(msg.WaitPast))
	for {
		changed := d.store.DelegationOperationsChanged()
		operation, err := d.scopedDelegationOperation(msg.ID, protocol.Deref(msg.SourceSessionID), protocol.Deref(msg.ProfileID), selected)
		if err != nil || seen == "" || operation.UpdatedAt != seen || delegationSettled(operation) {
			return operation, err
		}
		select {
		case <-changed:
		case <-callerGone:
			if d.stopping() {
				return nil, errDaemonStopping
			}
			return nil, errCallerGone
		case <-d.life.Done():
			return nil, errDaemonStopping
		}
	}
}

func (d *Daemon) handleDelegateStatusWS(client *wsClient, msg *protocol.DelegateStatusMessage) {
	operation, err := d.delegationStatus(msg, client.selectedProfile(), client.gone)
	if errors.Is(err, errCallerGone) {
		return
	}
	response := protocol.DelegationOperationMessage{
		Event:     protocol.EventDelegationOperation,
		Success:   err == nil,
		Operation: operation,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, response)
}
