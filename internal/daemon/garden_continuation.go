package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	continuationSourceExecution = "execution"

	directoryPresent     = "present"
	directoryMissing     = "missing"
	directoryUnavailable = "unavailable"
	directoryUnknown     = "unknown"
	directoryUnchecked   = "unchecked"
	directoryUnreachable = "unreachable"

	handoverReuseCwd       = "reuse_cwd"
	handoverRecreateBranch = "recreate_branch"
	handoverNeedsPlacement = "placement_required"
)

type seedContinuation struct {
	Execution         garden.Execution
	Outpost           string
	Resume            string
	Source            string
	LedgerAvailable   bool
	SessionLive       bool
	DirectoryState    string
	KeptConversation  *protocol.KeptConversation
	ResumeAvailable   bool
	ResumeReason      string
	ResumeCheckFailed bool
	OutpostLost       bool
	HandoverPlacement string
	PlacementReason   string
}

func (d *Daemon) gardenTime() time.Time {
	if d.home.gardenNow != nil {
		return d.home.gardenNow().UTC()
	}
	return time.Now().Add(d.clock.Advanced()).UTC()
}

func formatGardenTime(at time.Time) string {
	return at.UTC().Format(time.RFC3339Nano)
}

func (d *Daemon) initializeSeedLifecycle(seed garden.Seed) garden.Seed {
	if strings.TrimSpace(seed.StateChangedAt) == "" {
		seed.StateChangedAt = formatGardenTime(d.gardenTime())
	}
	return seed
}

func snapshotGardenExecution(session *protocol.Session, now time.Time) garden.Execution {
	if session == nil {
		return garden.Execution{}
	}
	execution := garden.Execution{
		SessionID:      protocol.TrimID(session.ID),
		Cwd:            strings.TrimSpace(session.Directory),
		Agent:          strings.TrimSpace(session.Agent),
		CapturedAt:     formatGardenTime(now),
		Branch:         strings.TrimSpace(protocol.Deref(session.Branch)),
		RepositoryRoot: strings.TrimSpace(protocol.Deref(session.MainRepo)),
	}
	return execution
}

func (d *Daemon) observedGardenExecution(session *protocol.Session, now time.Time) garden.Execution {
	if session == nil {
		return garden.Execution{}
	}
	return d.observedGardenExecutionOn(session, d.sessionPlace(session.ID), now)
}

func (d *Daemon) observedGardenExecutionOn(session *protocol.Session, place machine, now time.Time) garden.Execution {
	execution := snapshotGardenExecution(session, now)
	if place.Known() {
		execution.Machine = protocol.Ptr(place.ID())
	}
	if execution.Cwd == "" {
		return execution
	}
	if host := place.Outpost(); host != "" {
		return d.observedRemoteGardenExecution(host, execution)
	}
	cwd, ok := place.local(execution.Cwd)
	if !ok {
		return execution
	}
	var checkoutRoot, mainRepo, branch string
	err := d.gitExecution().Run(context.Background(), gitTask{Kind: gitTaskGarden, Lane: gitDeferred}, func(ctx context.Context, client *attngit.Client) error {
		root, rootErr := client.GetRepoRoot(ctx, cwd)
		if rootErr != nil {
			return rootErr
		}
		checkoutRoot = root
		mainRepo = client.ResolveMainRepoPath(ctx, root)
		if info, _ := client.GetBranchInfo(ctx, cwd); info != nil {
			branch = info.Branch
		}
		return nil
	})
	if err != nil || checkoutRoot == "" {
		execution.Branch = strings.TrimSpace(protocol.Deref(session.Branch))
		return execution
	}
	canonicalCwd := place.normalize(cwd).path
	canonicalRoot := place.normalize(checkoutRoot).path
	if rel, relErr := filepath.Rel(canonicalRoot, canonicalCwd); relErr == nil && rel != "." && rel != "" && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		execution.RepositorySubdir = rel
	}
	execution.RepositoryRoot = mainRepo
	if branch != "" {
		execution.Branch = strings.TrimSpace(branch)
	}
	if execution.Branch == "" {
		execution.Branch = strings.TrimSpace(protocol.Deref(session.Branch))
	}
	return execution
}

func (d *Daemon) observedRemoteGardenExecution(host string, execution garden.Execution) garden.Execution {
	inspection, err := d.inspectRemoteCheckout(context.Background(), host, execution.Cwd)
	if err != nil {
		d.logf("garden: kept the monitor view of %s: %v", execution.SessionID, err)
		return execution
	}
	if inspection.RepoRoot == "" {
		return execution
	}
	execution.RepositoryRoot, execution.RepositorySubdir = inspection.MainRepo, inspection.RepositorySubdir
	if inspection.Branch != "" {
		execution.Branch = inspection.Branch
	}
	return execution
}

func mergeGardenExecution(current, observed garden.Execution) garden.Execution {
	next := current
	if observed.SessionID != "" {
		next.SessionID = observed.SessionID
	}
	if next.Machine == nil && observed.Machine != nil {
		next.Machine = observed.Machine
	}
	if observed.Cwd != "" {
		next.Cwd = observed.Cwd
	}
	if observed.Agent != "" {
		next.Agent = observed.Agent
	}
	if observed.RepositoryRoot != "" {
		next.RepositoryRoot = observed.RepositoryRoot
	}
	if observed.RepositorySubdir != "" {
		next.RepositorySubdir = observed.RepositorySubdir
	}
	if observed.Branch != "" {
		next.Branch = observed.Branch
	}
	if observed.CapturedAt != "" {
		next.CapturedAt = observed.CapturedAt
	}
	return next
}

func (d *Daemon) updateGardenDispatch(
	sessionID protocol.SessionID,
	update func(garden.Execution) (garden.Execution, bool, error),
) (garden.Execution, error) {
	sessionID = protocol.TrimID(sessionID)
	if sessionID == "" {
		return garden.Execution{}, errors.New("garden execution needs a session id")
	}
	schema, err := d.dispatchesCollection()
	if err != nil {
		return garden.Execution{}, err
	}
	const attempts = 3
	var lastErr error
	for range attempts {
		current, doc, found, readErr := d.gardenDispatchDocument(sessionID)
		if readErr != nil {
			return garden.Execution{}, readErr
		}
		if !found {
			current.SessionID = sessionID
		}
		next, changed, updateErr := update(current)
		if updateErr != nil {
			return garden.Execution{}, updateErr
		}
		next.SessionID = sessionID
		if next.Machine == nil {
			if place := d.sessionPlace(sessionID); place.Known() {
				next.Machine = protocol.Ptr(place.ID())
				changed = true
			}
		}
		if !changed {
			return current, nil
		}
		body, encodeErr := next.Encode()
		if encodeErr != nil {
			return garden.Execution{}, encodeErr
		}
		expected := docstore.ExpectAbsent
		if found {
			expected = doc.Rev
		}
		fact := documentChangedFact(garden.Namespace, garden.CollectionDispatches, string(sessionID), false)
		commit := store.DocumentCommit{Write: store.DocumentWrite{
			Schema: *schema, ID: string(sessionID), Body: body, Expected: &expected,
		}, Fact: fact}
		var written store.DocumentWriteResult
		var writeErr error
		if current.Crown == "" && next.Crown != "" {
			var results []store.DocumentWriteResult
			watcher, _ := next.Dispatcher.Party()
			d.lockGardenRoles()
			results, writeErr = d.store.CommitGardenDispatchWrites([]store.DocumentCommit{commit}, store.SeedWatch{
				Watcher: watcher, SeedID: next.Crown,
			}, d.gardenTime())
			d.unlockGardenRoles()
			if writeErr == nil {
				written = results[0]
			}
		} else {
			written, writeErr = d.store.CommitDocumentWrite(commit.Write, fact, d.gardenTime())
		}
		if writeErr != nil {
			if docstore.IsConflict(writeErr) {
				lastErr = writeErr
				continue
			}
			return garden.Execution{}, writeErr
		}
		d.announceCommitted()
		d.rememberDispatchProjection(sessionID, next, written.Rev)
		return next, nil
	}
	return garden.Execution{}, fmt.Errorf(
		"dispatch %s changed under all %d metadata refresh attempts: %w", sessionID, attempts, lastErr)
}

func activeDispatchCrown(dispatch garden.Execution) string {
	if protocol.TrimID(dispatch.SupersededBy) != "" {
		return ""
	}
	return strings.TrimSpace(dispatch.Crown)
}

type gardenObservation struct {
	session   *protocol.Session
	execution garden.Execution
	startedAt time.Time
}

func (d *Daemon) observeGardenSession(sessionID protocol.SessionID) gardenObservation {
	session := d.store.Get(protocol.TrimID(sessionID))
	if session == nil {
		return gardenObservation{}
	}
	startedAt := d.gardenTime()
	return gardenObservation{session: session, execution: d.observedGardenExecution(session, startedAt), startedAt: startedAt}
}

func (d *Daemon) ensureObservedGardenExecution(sessionID protocol.SessionID, observed gardenObservation) (garden.Execution, error) {
	if observed.session == nil || observed.session.ID != protocol.TrimID(sessionID) {
		return d.ensureGardenExecution(sessionID)
	}
	return d.recordGardenExecution(observed)
}

func (d *Daemon) captureGardenSessionExecution(session *protocol.Session) (garden.Execution, error) {
	if session == nil || protocol.TrimID(session.ID) == "" {
		return garden.Execution{}, errors.New("garden execution needs a tracked session")
	}
	startedAt := d.gardenTime()
	return d.recordGardenExecution(gardenObservation{session: session, execution: d.observedGardenExecution(session, startedAt), startedAt: startedAt})
}

func (d *Daemon) recordGardenExecution(observed gardenObservation) (garden.Execution, error) {
	session, startedAt := observed.session, observed.startedAt
	return d.updateGardenDispatch(session.ID, func(current garden.Execution) (garden.Execution, bool, error) {
		if crown := activeDispatchCrown(current); crown != "" {
			seed, _, err := d.readSeed(crown)
			if err != nil {
				return current, false, err
			}
			profileID, err := d.store.SessionProfileID(session.ID)
			if err != nil {
				return current, false, err
			}
			if seed.ProfileID != profileID {
				return current, false, nil
			}
		}
		if capturedAt, err := time.Parse(time.RFC3339Nano, current.CapturedAt); err == nil && capturedAt.After(startedAt) {
			return current, false, nil
		}
		return mergeGardenExecution(current, observed.execution), true, nil
	})
}

func (d *Daemon) captureGardenSessionSnapshot(session *protocol.Session) (garden.Execution, error) {
	return d.updateGardenDispatch(session.ID, func(current garden.Execution) (garden.Execution, bool, error) {
		if crown := activeDispatchCrown(current); crown != "" {
			seed, _, err := d.readSeed(crown)
			if err != nil {
				return current, false, err
			}
			profileID, err := d.store.SessionProfileID(session.ID)
			if err != nil {
				return current, false, err
			}
			if seed.ProfileID != profileID {
				return current, false, nil
			}
		}
		observed := snapshotGardenExecution(session, d.gardenTime())
		return mergeGardenExecution(current, observed), true, nil
	})
}

func (d *Daemon) ensureGardenExecution(sessionID protocol.SessionID) (garden.Execution, error) {
	session := d.store.Get(protocol.TrimID(sessionID))
	if session == nil {
		if execution, ok := d.gardenDispatch(sessionID); ok && strings.TrimSpace(execution.Cwd) != "" && strings.TrimSpace(execution.Agent) != "" {
			return execution, nil
		}
		return garden.Execution{}, fmt.Errorf("session %s is not tracked, so its execution context cannot be saved", protocol.TrimID(sessionID))
	}
	return d.captureGardenSessionExecution(session)
}

func (d *Daemon) captureGardenExecutionsInDirectory(target machine, path string) {
	wanted := target.normalize(path)
	for _, session := range d.store.List("") {
		if !d.sessionPlace(session.ID).SameAs(target) || !target.normalize(session.Directory).AtOrBelow(wanted) {
			continue
		}
		if _, err := d.captureGardenSessionExecution(session); err != nil {
			d.logf("garden: preserving execution %s before directory removal: %v", session.ID, err)
		}
	}
}

func (d *Daemon) gardenKeepsBranch(target machine, repository, branch string) bool {
	repo := target.normalize(repository)
	branch = strings.TrimSpace(branch)
	if repo.Empty() || branch == "" {
		return false
	}
	keeps := false
	err := d.eachSeedExecutionOn(target, true, func(_ garden.Seed, execution normalizedExecution) {
		if !keeps && execution.branch == branch && execution.repositoryRoot.Equal(repo) {
			keeps = true
		}
	})
	if err != nil {
		d.logf("garden: checking whether %s still owns branch %s: %v", repository, branch, err)
		return true
	}
	return keeps
}

func (d *Daemon) normalizedSeedContinuation(seed garden.Seed) (garden.Execution, string, bool) {
	if executionID := protocol.TrimID(seed.LastExecutionID); executionID != "" {
		if execution, ok := d.gardenDispatch(executionID); ok {
			entry := d.store.SessionLedgerEntry(executionID)
			foreign := entry != nil && entry.ProfileID != seed.ProfileID
			if entry == nil {
				if live := d.store.Get(executionID); live != nil {
					foreign = live.ProfileID != seed.ProfileID
				}
			}
			if foreign {
				return garden.Execution{SessionID: executionID}, continuationSourceExecution, true
			}
			if entry != nil && entry.ProfileID == seed.ProfileID {
				execution.SessionID = entry.ID
				execution.Cwd = entry.Directory
				execution.Agent = entry.Agent
			}
			return execution, continuationSourceExecution, true
		}
	}
	return garden.Execution{}, "", false
}

func (d *Daemon) inspectContinuationDirectory(execution garden.Execution) (string, error) {
	cwd, ok := d.executionPlace(execution).local(execution.Cwd)
	if !ok {
		return directoryUnknown, nil
	}
	if d.checkoutCoord.coveringRestore(cwd) != nil {
		return directoryMissing, nil
	}
	if err := d.requireFinishedCheckout(cwd); err != nil {
		return directoryUnavailable, err
	}
	return continuationDirectoryState(checkout.Local(cwd)), nil
}

func continuationDirectoryState(directory checkout.Verdict) string {
	switch {
	case directory.Present():
		return directoryPresent
	case directory.Missing():
		return directoryMissing
	}
	return directoryUnavailable
}

func (d *Daemon) savedWorktreeRoot(execution garden.Execution) (string, bool) {
	place := d.executionPlace(execution)
	if !place.IsLocal() {
		return "", false
	}
	cwd := place.normalize(execution.Cwd)
	if cwd.Empty() {
		return "", false
	}
	subdir := filepath.Clean(strings.TrimSpace(execution.RepositorySubdir))
	if subdir == "" || subdir == "." {
		return cwd.path, true
	}
	if filepath.IsAbs(subdir) || subdir == ".." || strings.HasPrefix(subdir, ".."+string(filepath.Separator)) {
		return "", false
	}
	root := cwd.path
	for range strings.Split(subdir, string(filepath.Separator)) {
		root = filepath.Dir(root)
	}
	root = place.normalize(root).path
	if place.normalize(filepath.Join(root, subdir)).path != cwd.path {
		return "", false
	}
	return root, true
}

func (d *Daemon) branchCanBeRecreated(execution garden.Execution) (string, bool, string) {
	repo, ok := d.executionPlace(execution).local(execution.RepositoryRoot)
	branch := strings.TrimSpace(execution.Branch)
	if !ok || branch == "" {
		return "", false, "the saved execution has no verified repository and branch"
	}
	target, ok := d.savedWorktreeRoot(execution)
	if !ok {
		return "", false, "the saved worktree location could not be reconstructed"
	}
	switch saved := checkout.Local(target); {
	case saved.Err() != nil:
		return "", false, "the saved worktree location could not be verified"
	case !saved.Missing():
		return "", false, "the saved worktree location already exists"
	}
	if _, err := os.Stat(repo); err != nil {
		return "", false, "the saved repository is unavailable"
	}
	var branchExists bool
	var worktrees []attngit.WorktreeEntry
	err := d.gitExecution().Run(context.Background(), gitTask{Kind: gitTaskGarden, Lane: gitInteractive}, func(ctx context.Context, client *attngit.Client) error {
		exists, refErr := client.RefExists(ctx, repo, branch)
		branchExists = exists
		if refErr != nil || !exists {
			return refErr
		}
		live, listErr := client.ObserveLiveWorktrees(ctx, repo)
		worktrees = live
		return listErr
	})
	if err != nil {
		return "", false, "the saved repository could not be inspected"
	}
	if !branchExists {
		return "", false, "the saved branch no longer exists"
	}
	for _, worktree := range worktrees {
		if strings.TrimSpace(worktree.Branch) == branch {
			return "", false, "the saved branch is already checked out"
		}
	}
	return target, true, ""
}

func (d *Daemon) continuationForSeed(seed garden.Seed) *seedContinuation {
	return d.continuationWithChecks(seed, d.seedMachine(seed, d.resumableInItsSession))
}

func (d *Daemon) wakeContinuation(seed garden.Seed, scrutiny wakeScrutiny) *seedContinuation {
	checkLocalResume := presumeResumable
	if scrutiny == verifyTenderComesBack {
		checkLocalResume = d.resumableInItsSession
	}
	machine := d.seedMachine(seed, checkLocalResume)
	machine.judgingWake = true
	machine.checksReturn = scrutiny == verifyTenderComesBack
	return d.continuationWithChecks(seed, machine)
}

func (d *Daemon) seedMachine(seed garden.Seed, checkLocalResume func(harness.ConversationRef) harness.Availability) continuationMachine {
	execution, _, _ := d.normalizedSeedContinuation(seed)
	place := d.executionPlace(execution)
	switch {
	case place.IsRemote():
		return d.uncheckedOutpost(place.Outpost())
	case place.IsLocal():
		return continuationMachine{
			inspectDirectory: d.inspectContinuationDirectory,
			checkResume:      checkLocalResume,
		}
	default:
		return unknownContinuationMachine()
	}
}

func (d *Daemon) continuationOnItsMachine(seed garden.Seed) *seedContinuation {
	execution, _, _ := d.normalizedSeedContinuation(seed)
	place := d.executionPlace(execution)
	if !place.Known() {
		return d.continuationWithChecks(seed, unknownContinuationMachine())
	}
	host := place.Outpost()
	if host == "" {
		machine := d.seedMachine(seed, d.resumableInItsSession)
		machine.checksReturn = true
		return d.continuationWithChecks(seed, machine)
	}
	inspect := func(execution garden.Execution) (string, error) {
		if strings.TrimSpace(execution.Cwd) == "" {
			return directoryUnknown, nil
		}
		pausepoint.At(pausepoint.TenderDirectoryInspecting)
		directory := checkout.Decide(d.inspectRemoteCheckout(context.Background(), host, execution.Cwd))
		if err := directory.Err(); err != nil {
			if bridgeAnswered(err) {
				return directoryUnavailable, err
			}
			return directoryUnreachable, err
		}
		return continuationDirectoryState(directory), nil
	}
	checkResume := func(ref harness.ConversationRef) harness.Availability {
		profile, kind := "", harness.Terminal
		if entry := d.store.SessionLedgerEntry(execution.SessionID); entry != nil {
			profile, kind = entry.ProfileID, entry.Kind
		}
		readiness, err := d.placedConversationReadiness(execution.SessionID, host, string(ref.Harness), kind, profile, ref.ID, false)
		if err != nil {
			return harness.Availability{Reason: err.Error(), CheckFailed: true, OutpostLost: !bridgeAnswered(err)}
		}
		if !readiness.Known {
			return harness.Availability{Reason: fmt.Sprintf("conversation %s is no longer in %s's storage on outpost %q", ref.ID, ref.Harness, d.outpostName(host))}
		}
		return harness.Availability{Resumable: true}
	}
	return d.continuationWithChecks(seed, continuationMachine{
		outpost:          d.outpostName(host),
		unreachable:      d.outpostUnreachableReason(host),
		inspectDirectory: inspect,
		checkResume:      checkResume,
		checksReturn:     true,
	})
}

func unknownContinuationMachine() continuationMachine {
	return continuationMachine{
		inspectDirectory: func(garden.Execution) (string, error) { return directoryUnknown, nil },
		checkResume:      func(harness.ConversationRef) harness.Availability { return harness.Availability{} },
	}
}

func (d *Daemon) uncheckedOutpost(host string) continuationMachine {
	machine := continuationMachine{
		outpost:     d.outpostName(host),
		unreachable: d.outpostUnreachableReason(host),
		inspectDirectory: func(execution garden.Execution) (string, error) {
			if strings.TrimSpace(execution.Cwd) == "" {
				return directoryUnknown, nil
			}
			return directoryUnchecked, nil
		},
		checkResume: func(harness.ConversationRef) harness.Availability {
			return harness.Availability{Resumable: true}
		},
	}
	if _, _, err := d.outpostConn(host); err != nil {
		machine.inspectDirectory = func(execution garden.Execution) (string, error) {
			if strings.TrimSpace(execution.Cwd) == "" {
				return directoryUnknown, nil
			}
			return directoryUnreachable, nil
		}
	}
	return machine
}

func (d *Daemon) outpostUnreachableReason(host string) string {
	if _, err := d.machineByID(host); err != nil {
		return err.Error()
	}
	return fmt.Sprintf("outpost %q is unreachable; Resume returns when it is back", d.outpostName(host))
}

type continuationMachine struct {
	outpost          string
	unreachable      string
	inspectDirectory func(garden.Execution) (string, error)
	checkResume      func(harness.ConversationRef) harness.Availability
	judgingWake      bool
	checksReturn     bool
}

func (m continuationMachine) onIt() string {
	if m.outpost == "" {
		return ""
	}
	return fmt.Sprintf(" on outpost %q", m.outpost)
}

func (d *Daemon) continuationWithChecks(seed garden.Seed, machine continuationMachine) *seedContinuation {
	execution, source, ok := d.normalizedSeedContinuation(seed)
	key, member := d.seedResumeMember(seed, execution.SessionID)
	if !ok && !member {
		return nil
	}
	entry := d.store.SessionLedgerEntry(execution.SessionID)
	directoryState, inspectionErr := machine.inspectDirectory(execution)
	continuation := &seedContinuation{
		Execution:         execution,
		Source:            source,
		LedgerAvailable:   entry != nil,
		DirectoryState:    directoryState,
		HandoverPlacement: handoverNeedsPlacement,
	}
	planPlacement := func() {
		if !machine.judgingWake {
			d.planSeedHandoverPlacement(continuation, machine)
		}
	}
	if !machine.judgingWake {
		continuation.KeptConversation = d.keptConversationForSession(execution.SessionID)
	}
	if entry != nil && entry.ProfileID == seed.ProfileID {
		continuation.Resume = strings.TrimSpace(d.store.GetResumeSessionID(entry.ID))
	}
	if member {
		if retired, ok := d.retiredCrewMember(key.String()); ok {
			continuation.ResumeReason = retiredMemberError(retired).Error()
		} else {
			continuation.ResumeAvailable = true
		}
		planPlacement()
		return continuation
	}
	continuation.Outpost = machine.outpost
	if live := d.store.Get(protocol.TrimID(execution.SessionID)); !machine.judgingWake && live != nil && d.sessionHasLiveWorker(live.ID) {
		continuation.SessionLive = true
		continuation.ResumeAvailable = true
		if continuation.DirectoryState == directoryPresent {
			continuation.HandoverPlacement = handoverReuseCwd
		} else {
			continuation.PlacementReason = "choose a reachable place for the new agent"
		}
		return continuation
	}
	if !continuation.LedgerAvailable {
		continuation.ResumeReason = "the original session is no longer in the ledger"
		planPlacement()
		return continuation
	}
	planPlacement()
	if _, ok := d.store.LaunchIntent(execution.SessionID); !ok {
		continuation.ResumeReason = "the session ledger has no saved launch contract"
		return continuation
	}
	if inspectionErr != nil {
		continuation.ResumeReason = fmt.Sprintf("the original directory could not be checked: %v", inspectionErr)
		var unfinished *unfinishedCheckoutError
		if errors.As(inspectionErr, &unfinished) {
			continuation.ResumeReason = unfinished.Error()
		}
		if continuation.DirectoryState == directoryUnreachable {
			continuation.ResumeReason = machine.unreachable
			continuation.OutpostLost = true
		}
		continuation.ResumeCheckFailed = true
		return continuation
	}
	switch continuation.DirectoryState {
	case directoryPresent, directoryUnchecked:
	case directoryMissing:
		if !machine.checksReturn {
			break
		}
		refusal, err := d.worktreeReturnRefusal(execution, continuation.Resume)
		if err != nil {
			continuation.ResumeReason = fmt.Sprintf("whether the worktree%s at %s can come back could not be checked: %v", machine.onIt(), execution.Cwd, err)
			continuation.ResumeCheckFailed = true
			continuation.OutpostLost = machine.outpost != "" && !bridgeAnswered(err)
			return continuation
		}
		if refusal != "" {
			continuation.ResumeReason = fmt.Sprintf("the original directory no longer exists%s: %s; %s", machine.onIt(), execution.Cwd, refusal)
			return continuation
		}
	case directoryUnknown:
		continuation.ResumeReason = "the original directory was not saved"
		return continuation
	case directoryUnreachable:
		continuation.ResumeReason = machine.unreachable
		continuation.ResumeCheckFailed = true
		return continuation
	default:
		continuation.ResumeReason = fmt.Sprintf("the original directory cannot be opened%s: %s", machine.onIt(), execution.Cwd)
		return continuation
	}
	resumeID := continuation.Resume
	agentName := strings.TrimSpace(execution.Agent)
	if resumeID == "" || agentName == "" {
		continuation.ResumeReason = "the original conversation identity is unavailable"
		return continuation
	}
	if availability := machine.checkResume(harness.ConversationRef{Harness: harness.ID(agentName), Session: execution.SessionID, ID: resumeID, Dir: execution.Cwd}); !availability.Resumable {
		continuation.ResumeReason = "the original conversation is unavailable: " + availability.Reason
		continuation.ResumeCheckFailed = availability.CheckFailed
		continuation.OutpostLost = availability.OutpostLost
		return continuation
	}
	continuation.ResumeAvailable = true
	return continuation
}

func (d *Daemon) planSeedHandoverPlacement(continuation *seedContinuation, machine continuationMachine) {
	if machine.outpost != "" {
		continuation.PlacementReason = fmt.Sprintf("the original directory is on outpost %q; choose a directory for the new agent", machine.outpost)
		return
	}
	switch continuation.DirectoryState {
	case directoryPresent:
		continuation.HandoverPlacement = handoverReuseCwd
	case directoryMissing:
		if _, safe, reason := d.branchCanBeRecreated(continuation.Execution); safe {
			continuation.HandoverPlacement = handoverRecreateBranch
		} else {
			continuation.PlacementReason = reason
		}
	case directoryUnknown:
		continuation.PlacementReason = "choose a directory for the new agent"
	default:
		continuation.PlacementReason = "the original directory could not be verified"
	}
}

func continuationToProtocol(continuation *seedContinuation) *protocol.SeedContinuation {
	if continuation == nil {
		return nil
	}
	execution := continuation.Execution
	out := &protocol.SeedContinuation{
		ExecutionID:       string(execution.SessionID),
		KeptConversation:  continuation.KeptConversation,
		Source:            continuation.Source,
		SessionLive:       continuation.SessionLive,
		Agent:             execution.Agent,
		Cwd:               execution.Cwd,
		DirectoryState:    continuation.DirectoryState,
		ResumeAvailable:   continuation.ResumeAvailable,
		HandoverPlacement: continuation.HandoverPlacement,
	}
	if value := continuation.Outpost; value != "" {
		out.Outpost = protocol.Ptr(value)
	}
	if value := continuation.Resume; value != "" {
		out.NativeConversationID = protocol.Ptr(value)
	}
	if value := strings.TrimSpace(execution.RepositoryRoot); value != "" {
		out.RepositoryRoot = protocol.Ptr(value)
	}
	if value := strings.TrimSpace(execution.RepositorySubdir); value != "" {
		out.RepositorySubdir = protocol.Ptr(value)
	}
	if value := strings.TrimSpace(execution.Branch); value != "" {
		out.Branch = protocol.Ptr(value)
	}
	if value := strings.TrimSpace(continuation.ResumeReason); value != "" {
		out.ResumeReason = protocol.Ptr(value)
	}
	if value := strings.TrimSpace(continuation.PlacementReason); value != "" {
		out.PlacementReason = protocol.Ptr(value)
	}
	return out
}

func (d *Daemon) decorateSeedContinuation(wire *protocol.Seed, seed garden.Seed) {
	if wire == nil {
		return
	}
	wire.Continuation = continuationToProtocol(d.continuationForSeed(seed))
}
