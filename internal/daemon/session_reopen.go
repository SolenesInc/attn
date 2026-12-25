package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/garden"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const (
	branchStateLocal      = "local"
	branchStateRemoteOnly = "remote_only"
	branchStateGone       = "gone"
	branchStateMerged     = "merged"
)

type branchInspection struct {
	State             string
	Remote            string
	AlreadyCheckedOut bool
	RepoMissing       bool
	StaleRegistration bool
	Registered        []string
	MissingElsewhere  []attngit.WorktreeEntry
}

type sessionReopenVerdict struct {
	SessionID      protocol.SessionID
	Entry          *protocol.SessionLedgerEntry
	Kind           harness.Kind
	Execution      garden.Execution
	Resume         string
	Live           bool
	Reopenable     bool
	Reason         string
	Warning        string
	Actions        []protocol.SessionReopenAction
	DirectoryState string
	BranchState    string
	ProfileID      string
	ProfileDeleted bool
	RecreatePath   string
	Inspection     branchInspection
	BranchMerged   bool
	directory      checkout.Verdict
	saved          *store.SavedCheckout
	pending        string
}

func (v *sessionReopenVerdict) offers(action protocol.SessionReopenAction) bool {
	for _, offered := range v.Actions {
		if offered == action {
			return true
		}
	}
	return false
}

func (v *sessionReopenVerdict) toProtocol() *protocol.SessionReopen {
	out := &protocol.SessionReopen{
		Reopenable:     v.Reopenable,
		Actions:        v.Actions,
		DirectoryState: v.DirectoryState,
		ProfileID:      v.ProfileID,
		ProfileDeleted: v.ProfileDeleted,
	}
	if out.Actions == nil {
		out.Actions = []protocol.SessionReopenAction{}
	}
	if v.Reason != "" {
		out.Reason = protocol.Ptr(v.Reason)
	}
	if v.Warning != "" {
		out.Warning = protocol.Ptr(v.Warning)
	}
	if v.BranchState != "" {
		out.BranchState = protocol.Ptr(v.BranchState)
	}
	return out
}

func (v *sessionReopenVerdict) applyInspection(inspection protocol.ReopenInspection) {
	machine := inspection.Verdict
	v.Reopenable, v.Actions = machine.Reopenable, machine.Actions
	v.DirectoryState, v.BranchState = machine.DirectoryState, protocol.Deref(machine.BranchState)
	v.Reason, v.Warning = protocol.Deref(machine.Reason), protocol.Deref(machine.Warning)
	v.RecreatePath = inspection.RecreatePath
	v.Inspection = branchInspection{State: v.BranchState, Remote: inspection.Remote, StaleRegistration: inspection.StaleRegistration}
}

func (v *sessionReopenVerdict) machineTarget() protocol.ReopenTarget {
	return protocol.ReopenTarget{
		SessionID: v.SessionID, Conversation: v.Resume,
		Cwd: v.Execution.Cwd, Agent: v.Execution.Agent, Kind: v.Kind, Branch: v.Execution.Branch,
		Repository: v.Execution.RepositoryRoot, RepositorySubdir: v.Execution.RepositorySubdir,
	}
}

func (d *Daemon) reopenExecutionFromLedger(entry *protocol.SessionLedgerEntry) garden.Execution {
	execution, _ := d.gardenDispatch(entry.ID)
	execution.SessionID = entry.ID
	if execution.Cwd == "" {
		execution.Cwd = entry.Directory
	}
	if execution.Agent == "" {
		execution.Agent = entry.Agent
	}
	if execution.Branch == "" {
		execution.Branch = protocol.Deref(entry.Branch)
	}
	if execution.RepositoryRoot == "" {
		execution.RepositoryRoot = protocol.Deref(entry.MainRepo)
	}
	return execution
}

func (d *Daemon) planReopenProfile(verdict *sessionReopenVerdict) {
	profileID, err := d.store.SessionProfileID(verdict.SessionID)
	if err != nil {
		d.logf("reopen: reading the profile of session %s: %v", verdict.SessionID, err)
	}
	verdict.ProfileID = profileID
	if profileID == "" {
		verdict.ProfileDeleted = true
		return
	}
	profile, err := d.store.GetProfile(profileID)
	verdict.ProfileDeleted = err != nil || profile.Deleted()
}

func (d *Daemon) decideReopenPlace(
	ctx context.Context,
	verdict *sessionReopenVerdict,
	hasLaunchIntent bool,
	gitView reopenGit,
) error {
	conversation, conversationReason := d.reopenConversation(verdict.Execution, verdict.Kind, verdict.Resume, verdict.directory)
	if !hasLaunchIntent {
		conversation = false
		conversationReason = fmt.Sprintf("session %s has no saved launch contract, so its exact agent configuration cannot be restored", verdict.SessionID)
	}

	switch verdict.DirectoryState {
	case directoryPresent:
		if !conversation {
			verdict.Reason = conversationReason
			return nil
		}
		verdict.Reopenable = true
		verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}
		return nil
	case directoryMissing:
		return d.decideMissingDirectory(ctx, verdict, conversation, conversationReason, gitView)
	case directoryUnknown:
		verdict.Reason = fmt.Sprintf("session %s saved no directory to reopen in", verdict.SessionID)
		return nil
	default:
		if verdict.Reason == "" {
			verdict.Reason = "its directory cannot be opened"
		}
		return nil
	}
}

func (d *Daemon) decideMissingDirectory(
	ctx context.Context,
	verdict *sessionReopenVerdict,
	conversation bool,
	conversationReason string,
	gitView reopenGit,
) error {
	gone := "its directory no longer exists"
	repo := strings.TrimSpace(verdict.Execution.RepositoryRoot)
	branch := strings.TrimSpace(verdict.Execution.Branch)
	if repo == "" || branch == "" {
		verdict.Reason = gone + ", and it was not a worktree attn can put back"
		return nil
	}
	inspection, err := gitView.BranchAvailability(ctx, repo, branch)
	if err != nil {
		return fmt.Errorf("inspect branch %s in %s: %w", branch, repo, err)
	}
	verdict.Inspection = inspection
	if inspection.RepoMissing {
		verdict.Reason = gone + ", and its repository is gone too"
		return nil
	}
	verdict.BranchState = inspection.State

	candidates := slices.Clone(inspection.Registered)
	if rows, err := d.store.SavedCheckoutsFor(repo, "", branch); err != nil {
		return fmt.Errorf("read saved checkouts of %s: %w", branch, err)
	} else {
		for _, row := range rows {
			candidates = append(candidates, row.Path)
		}
	}
	target, targetOK := d.worktreeRootOf(verdict.Execution, candidates)
	if !targetOK {
		verdict.Reason = gone + ", and it was not a worktree attn can put back"
		return nil
	}
	verdict.RecreatePath = target
	verdict.Execution.RepositorySubdir = subdirWithin(target, verdict.Execution.Cwd)
	switch at := checkout.Local(target); {
	case at.Err() != nil:
		verdict.Reason = fmt.Sprintf("%s, and %s cannot be checked: %v", gone, target, at.Err())
		return nil
	case !at.Missing():
		verdict.Reason = fmt.Sprintf("%s, but %s is still there, so attn will not put the worktree back over it", gone, target)
		return nil
	}

	if !conversation {
		verdict.Reason = conversationReason + ", and " + gone
		return nil
	}
	if inspection.AlreadyCheckedOut {
		verdict.Reason = fmt.Sprintf("%s, and branch %s is checked out somewhere else already", gone, branch)
		return nil
	}
	if head, taken := d.otherHeadRegisteredAt(verdict.Execution, inspection, target); taken {
		verdict.Reason = fmt.Sprintf("%s, but git still has a worktree on %s registered at %s, not on branch %s, so attn will not replace it",
			gone, head, target, branch)
		return nil
	}
	if decided, err := d.decideSavedReturn(ctx, verdict, gone, repo, target, branch); decided || err != nil {
		return err
	}

	switch inspection.State {
	case branchStateLocal:
		holds, err := gitView.BranchHoldsDirectory(ctx, repo, branch, verdict.Execution.RepositorySubdir)
		if err != nil {
			return fmt.Errorf("inspect branch %s in %s: %w", branch, repo, err)
		}
		if holds {
			verdict.Reopenable = true
			verdict.Warning = fmt.Sprintf("%s; reopening puts the worktree back from branch %s", gone, branch)
			verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}
			return nil
		}
		verdict.Reason = fmt.Sprintf("%s; branch %s is still here but has no %s, so the worktree can be put back and the session starts at its root",
			gone, branch, verdict.Execution.RepositorySubdir)
		verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionRecreateWorktreeAndReopen}
	case branchStateRemoteOnly:
		verdict.Reason = fmt.Sprintf("%s; branch %s is only on %s, so it has to be fetched first",
			gone, branch, inspection.Remote)
		verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionFetchRecreateAndReopen}
	default:
		verdict.BranchState, verdict.Reason = d.goneBranchVerdict(verdict, gone, branch)
	}
	return nil
}

func (d *Daemon) decideSavedReturn(ctx context.Context, verdict *sessionReopenVerdict, gone, repo, root, branch string) (bool, error) {
	back, err := d.savedReturnFor(repo, root, branch)
	if err != nil {
		return true, fmt.Errorf("read saved checkouts of %s: %w", root, err)
	}
	if back.refuse != "" {
		verdict.Reason = gone + "; " + back.refuse
		return true, nil
	}
	if back.pending != "" {
		verdict.pending = back.pending
		verdict.Reopenable = true
		verdict.Warning = fmt.Sprintf("%s; %s", gone, back.pending)
		verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}
		return true, nil
	}
	if back.row == nil {
		return false, nil
	}
	moved, err := d.checkSavedTip(ctx, *back.row)
	if err != nil {
		return true, fmt.Errorf("inspect branch %s in %s: %w", branch, repo, err)
	}
	if moved != "" {
		verdict.Reason = gone + "; " + moved
		return true, nil
	}
	verdict.saved = back.row
	verdict.Reopenable = true
	verdict.Warning = strings.Join(append([]string{gone, "reopening puts back the checkout attn saved there"}, changedSources(*back.row)...), "; ")
	verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}
	return true, nil
}

func (d *Daemon) otherHeadRegisteredAt(execution garden.Execution, inspection branchInspection, root string) (string, bool) {
	place := d.executionPlace(execution)
	for _, registered := range inspection.MissingElsewhere {
		if place.normalize(registered.Path).path != root {
			continue
		}
		if registered.Branch == "" {
			return "a detached HEAD", true
		}
		return "branch " + registered.Branch, true
	}
	return "", false
}

func (d *Daemon) worktreeRootOf(execution garden.Execution, registered []string) (string, bool) {
	if strings.TrimSpace(execution.RepositorySubdir) != "" {
		return d.savedWorktreeRoot(execution)
	}
	place := d.executionPlace(execution)
	if !place.IsLocal() {
		return "", false
	}
	cwd := place.normalize(execution.Cwd).path
	repository := place.normalize(execution.RepositoryRoot).path
	if cwd == "" || repository == "" {
		return "", false
	}
	candidates := slices.Clone(registered)
	for _, row := range d.store.ListWorktreesByRepo(repository) {
		if row.Branch == strings.TrimSpace(execution.Branch) {
			candidates = append(candidates, row.Path)
		}
	}
	candidates = append(candidates, attngit.GenerateWorktreePath(repository, strings.TrimSpace(execution.Branch)))
	for _, candidate := range candidates {
		root := place.normalize(candidate).path
		if root == "" || root == repository {
			continue
		}
		if root == cwd || strings.HasPrefix(cwd, root+string(os.PathSeparator)) {
			return root, true
		}
	}
	if checkout.Local(filepath.Dir(cwd)).Present() && !insideACheckout(filepath.Dir(cwd)) {
		return cwd, true
	}
	return "", false
}

func insideACheckout(dir string) bool {
	for {
		if _, err := os.Lstat(filepath.Join(dir, ".git")); err == nil {
			return true
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return false
		}
		dir = parent
	}
}

func subdirWithin(root, cwd string) string {
	relative, err := filepath.Rel(root, cwd)
	if err != nil || relative == "." {
		return ""
	}
	return relative
}

func (d *Daemon) goneBranchVerdict(verdict *sessionReopenVerdict, gone, branch string) (string, string) {
	merged := verdict.BranchMerged
	state := branchStateGone
	tail := fmt.Sprintf("branch %s is gone from this repository and its remotes", branch)
	if merged {
		state = branchStateMerged
		tail = fmt.Sprintf("branch %s was merged and is gone from this repository and its remotes", branch)
	}
	if gone == "" {
		return state, tail
	}
	return state, gone + "; " + tail
}

func (d *Daemon) branchMerged(sessionID protocol.SessionID, branch string) bool {
	if branch == "" {
		return false
	}
	for _, record := range d.store.ListSessionPullRequests(sessionID) {
		if strings.TrimSpace(record.HeadBranch) == branch && strings.EqualFold(record.State, "merged") {
			return true
		}
	}
	return false
}

func (d *Daemon) reopenConversation(execution garden.Execution, kind harness.Kind, resumeID string, directory checkout.Verdict) (bool, string) {
	if resumeID == "" {
		return false, "no conversation id was saved for this session, so there is nothing to resume"
	}
	availability := d.conversationResumable(harness.ConversationRef{Harness: harness.ID(strings.TrimSpace(execution.Agent)), Session: execution.SessionID, ID: resumeID, Dir: execution.Cwd, DirMissing: directory.Missing()}, kind)
	return availability.Resumable, availability.Reason
}

func (d *Daemon) resumableInItsSession(ref harness.ConversationRef) harness.Availability {
	return d.conversationResumable(ref, d.kindOf(ref.Session))
}

func (d *Daemon) conversationResumable(ref harness.ConversationRef, kind harness.Kind) harness.Availability {
	if _, err := d.harness(string(ref.Harness)); err != nil {
		return harness.Availability{Reason: fmt.Sprintf("agent %q is not installed here, so its conversation cannot be resumed", ref.Harness)}
	}
	if ref.Profile == "" && ref.Session != "" {
		ref.Profile, _ = d.store.SessionProfileID(ref.Session)
	}
	return d.adapterOf(ref.Harness, kind).Conversations().Check(context.Background(), []harness.ConversationRef{ref})[ref]
}

type sessionReopenOutcome struct {
	SessionID       protocol.SessionID
	ProfileID       string
	Directory       string
	Action          protocol.SessionReopenAction
	AlreadyRunning  bool
	WorktreeCreated string
	launch          launchCompletion
}

func (d *Daemon) reopenSession(
	sessionID protocol.SessionID, action protocol.SessionReopenAction, beside *launchPlacement,
) (*sessionReopenOutcome, error) {
	trimmed := protocol.TrimID(sessionID)
	if pid, ok := d.knownSessionProfile(trimmed); ok {
		if entry := d.profileStore(pid).SessionLedgerEntry(trimmed); entry != nil && protocol.Deref(entry.Host) == "" && strings.TrimSpace(entry.Agent) != "" {
			d.awaitHarness(entry.Agent)
		}
	}
	var outcome *sessionReopenOutcome
	err := d.resumeAsMember(protocol.TrimID(sessionID), func() error {
		return d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
			var reopenErr error
			outcome, reopenErr = d.reopenSessionProtected(protection, sessionID, action, beside)
			return reopenErr
		})
	})
	if outcome != nil {
		outcome.launch.finish()
	}
	return outcome, err
}

func (d *Daemon) reopenSessionProtected(
	protection foregroundCleanupProtection, sessionID protocol.SessionID, action protocol.SessionReopenAction, beside *launchPlacement,
) (*sessionReopenOutcome, error) {
	sessionID = protocol.TrimID(sessionID)
	if sessionID == "" {
		return nil, fmt.Errorf("session_id is required")
	}
	lifecycleLock := d.lockSessionLifecycle(sessionID)
	defer lifecycleLock.unlock()

	var entry *protocol.SessionLedgerEntry
	if pid, ok := d.knownSessionProfile(sessionID); ok {
		entry = d.profileStore(pid).SessionLedgerEntry(sessionID)
	}
	if entry == nil {
		return nil, fmt.Errorf(
			"no ledger row for session %s on this daemon; a session that ran before the ledger, or on another "+
				"daemon, is not here. Its seed may still hand the work over from its saved dispatch", sessionID)
	}
	verdict, err := d.resolveReopen(protection.Context(), *entry)
	if err != nil {
		return nil, fmt.Errorf("resolve reopen eligibility for session %s: %w", sessionID, err)
	}
	if verdict.Live {
		return &sessionReopenOutcome{
			SessionID:      sessionID,
			ProfileID:      verdict.ProfileID,
			Directory:      entry.Directory,
			Action:         protocol.SessionReopenActionReopen,
			AlreadyRunning: true,
		}, nil
	}
	if action == "" {
		action = protocol.SessionReopenActionReopen
	}
	if !verdict.offers(action) {
		return nil, &reopenRefusedError{verdict: &verdict, action: action}
	}
	return d.performReopenLocked(protection, &verdict, action, beside)
}

type reopenRefusedError struct {
	verdict *sessionReopenVerdict
	action  protocol.SessionReopenAction
}

func (e *reopenRefusedError) Error() string {
	reason := strings.TrimSpace(e.verdict.Reason)
	if reason == "" {
		reason = "the saved execution does not allow it"
	}
	if len(e.verdict.Actions) == 0 {
		return fmt.Sprintf("%s cannot be reopened: %s", e.verdict.SessionID, reason)
	}
	offered := make([]string, 0, len(e.verdict.Actions))
	for _, offer := range e.verdict.Actions {
		offered = append(offered, string(offer))
	}
	return fmt.Sprintf("%s cannot be reopened with %s: %s. Offered instead: %s",
		e.verdict.SessionID, e.action, reason, strings.Join(offered, ", "))
}

func (d *Daemon) performReopenLocked(
	protection foregroundCleanupProtection,
	verdict *sessionReopenVerdict,
	action protocol.SessionReopenAction,
	beside *launchPlacement,
) (*sessionReopenOutcome, error) {
	profileID := verdict.ProfileID
	if _, err := d.liveLaunchProfile(profileID); err != nil {
		return nil, fmt.Errorf("reopen %s: %w", verdict.SessionID, err)
	}
	plan := sessionReopenPlan{
		SessionID: verdict.SessionID,
		ProfileID: profileID,
		Beside:    beside,
	}
	directory := verdict.Execution.Cwd
	created := ""

	switch action {
	case protocol.SessionReopenActionReopen:
		if verdict.DirectoryState != directoryMissing {
			break
		}
		recreated, err := d.returnToWorktree(protection.Context(), worktreeReturn{host: protocol.Deref(verdict.Entry.Host), target: verdict.machineTarget()})
		if err != nil {
			return nil, err
		}
		created, directory = recreated.Path, recreated.Cwd
	case protocol.SessionReopenActionRecreateWorktreeAndReopen,
		protocol.SessionReopenActionFetchRecreateAndReopen:
		recreated, err := Call[protocol.ReopenWorktreeResult](protection.Context(), d.router(), protocol.ReopenWorktreeMessage{
			Cmd: protocol.CmdReopenWorktree, Host: protocol.Deref(verdict.Entry.Host), Target: verdict.machineTarget(),
			Action: action, RecreatePath: verdict.RecreatePath, Remote: verdict.Inspection.Remote, StaleRegistration: verdict.Inspection.StaleRegistration,
		})
		if err != nil {
			return nil, err
		}
		created, directory = recreated.Path, recreated.Cwd
	default:
		return nil, fmt.Errorf("%q is not a reopen action", action)
	}
	var err error
	if plan.Start, err = d.admitSessionDirectory(protection.Context(), verdict.SessionID, directory); err != nil {
		return nil, err
	}

	outcome, err := d.reopenSessionRuntimeProtected(protection, plan)
	if err != nil {
		return nil, err
	}
	return &sessionReopenOutcome{
		SessionID:       outcome.SessionID,
		ProfileID:       outcome.ProfileID,
		Directory:       directory,
		Action:          action,
		AlreadyRunning:  outcome.AlreadyRunning,
		WorktreeCreated: created,
		launch:          outcome.launch,
	}, nil
}

type worktreeReturn struct {
	host   string
	target protocol.ReopenTarget
}

func (d *Daemon) executionReturn(execution garden.Execution, conversation string) worktreeReturn {
	target := protocol.ReopenTarget{
		SessionID: execution.SessionID, Conversation: conversation, Cwd: execution.Cwd, Agent: execution.Agent,
		Kind: harness.Terminal, Branch: execution.Branch, Repository: execution.RepositoryRoot, RepositorySubdir: execution.RepositorySubdir,
	}
	if entry := d.store.SessionLedgerEntry(execution.SessionID); entry != nil {
		target.Kind = entry.Kind
	}
	return worktreeReturn{host: d.executionPlace(execution).Outpost(), target: target}
}

func (d *Daemon) worktreeReturnRefusal(execution garden.Execution, conversation string) (string, error) {
	back := d.executionReturn(execution, conversation)
	inspection, err := Call[protocol.ReopenInspection](context.Background(), d.router(), protocol.ReopenInspectMessage{
		Cmd: protocol.CmdReopenInspect, Host: back.host, Target: back.target, HasLaunchIntent: true,
	})
	switch {
	case err != nil:
		return "", err
	case !inspection.Verdict.Reopenable || !slices.Contains(inspection.Verdict.Actions, protocol.SessionReopenActionReopen):
		return protocol.Deref(inspection.Verdict.Reason), nil
	}
	return "", nil
}

// outpostWorktreeReturnTripwire ends a return that an outpost stopped answering, so callers waiting
// on it fail and retry. Receipt: on a laptop also running a test suite, restoring a saved checkout of
// 100,000 files took 27 s and recreating it with git worktree add 35 s.
const outpostWorktreeReturnTripwire = 15 * time.Minute

const OutpostWorktreeReturnTimer stepclock.Name = "outpost-worktree-return"

type worktreeReturnRefused struct{ reason string }

func (e worktreeReturnRefused) Error() string { return e.reason }

func (d *Daemon) returnToWorktree(ctx context.Context, back worktreeReturn) (protocol.ReopenWorktreeResult, error) {
	result, err := d.worktreeReturns().Do(ctx, back.target.SessionID, func(ctx context.Context) (protocol.ReopenWorktreeResult, error) {
		msg := protocol.ReopenWorktreeMessage{Cmd: protocol.CmdReopenWorktree, Host: back.host, Target: back.target, Action: protocol.SessionReopenActionReopen}
		if back.host == "" {
			return Call[protocol.ReopenWorktreeResult](ctx, d.router(), msg)
		}
		expired := fmt.Errorf("%s did not put back the worktree of session %s within %s", back.host, back.target.SessionID, outpostWorktreeReturnTripwire)
		ctx, cancel := context.WithCancelCause(ctx)
		defer cancel(nil)
		deadline := d.clock.AfterFunc(OutpostWorktreeReturnTimer, outpostWorktreeReturnTripwire, func() { cancel(expired) })
		defer deadline.Stop()
		result, err := Call[protocol.ReopenWorktreeResult](ctx, d.router(), msg)
		if err != nil && errors.Is(context.Cause(ctx), expired) {
			return result, expired
		}
		return result, err
	})
	if err == nil && result.Refused != nil {
		return result, worktreeReturnRefused{reason: *result.Refused}
	}
	return result, err
}

func (d *Daemon) admitRecordedStart(ctx context.Context, session *protocol.Session, directory string) (checkout.Admission, error) {
	local := d.machineOnWire(session.Host).IsLocal()
	if local {
		restoreKey := d.sharedCheckoutKey(ctx, directory)
		if restoreKey.mainRepo == "" || restoreKey.branch == "" {
			if entry := d.store.SessionLedgerEntry(session.ID); entry != nil {
				fallback := normalizeCheckoutKey(checkoutKey{
					path:     directory,
					mainRepo: protocol.Deref(entry.Repository),
					branch:   protocol.Deref(entry.Branch),
				})
				if restoreKey.mainRepo == "" {
					restoreKey.mainRepo = fallback.mainRepo
				}
				if restoreKey.branch == "" {
					restoreKey.branch = fallback.branch
				}
			}
		}
		if err := d.checkoutCoord.awaitRestore(ctx, restoreKey); err != nil {
			return checkout.Admission{}, err
		}
		chatMissing := false
		if checkout.Local(directory).Missing() {
			entry := d.store.SessionLedgerEntry(session.ID)
			if entry == nil {
				return checkout.Admission{}, fmt.Errorf("session %s is not in the ledger", session.ID)
			}
			returned, err := d.returnToWorktree(ctx, d.executionReturn(d.reopenExecutionFromLedger(entry), d.store.GetResumeSessionID(session.ID)))
			var refused worktreeReturnRefused
			switch {
			case errors.As(err, &refused) && d.chat(session):
				chatMissing = true
			case err != nil:
				return checkout.Admission{}, fmt.Errorf("its directory %s is gone: %w", directory, err)
			default:
				directory = returned.Cwd
			}
		}
		if err := d.requireFinishedCheckout(directory); err != nil {
			return checkout.Admission{}, err
		}
		if !chatMissing {
			if dir := checkout.Local(directory); !dir.Present() {
				if dir.Err() != nil {
					return checkout.Admission{}, fmt.Errorf("its directory %s cannot be opened: %w", directory, dir.Err())
				}
				return checkout.Admission{}, fmt.Errorf("its directory %s is not available", directory)
			}
		}
	}
	return checkout.AdmitRecorded(string(session.ID), d.admissionMachine(session.Host), directory)
}

func (d *Daemon) worktreeReturns() *sharedCalls[protocol.SessionID, protocol.ReopenWorktreeResult] {
	d.reopenGitMu.Lock()
	defer d.reopenGitMu.Unlock()
	if d.returningWorktrees == nil {
		d.returningWorktrees = newDetachedSharedCalls[protocol.SessionID, protocol.ReopenWorktreeResult](&d.life, "worktreeReturn")
	}
	return d.returningWorktrees
}

func reopenDirectoryInsideWorktree(worktree string, execution garden.Execution, rootAllowed bool) (string, error) {
	subdir := strings.TrimSpace(execution.RepositorySubdir)
	if subdir == "" || subdir == "." {
		return worktree, nil
	}
	candidate := localMachine().canonicalize(worktree + string(os.PathSeparator) + subdir).path
	if checkout.Local(candidate).Present() {
		return candidate, nil
	}
	if rootAllowed {
		return worktree, nil
	}
	return "", fmt.Errorf("the worktree is back at %s, but it has no %s to start in", worktree, subdir)
}

func (d *Daemon) recreateReopenWorktreeProtected(
	protection foregroundCleanupProtection,
	verdict *sessionReopenVerdict,
	action protocol.SessionReopenAction,
	lease *checkoutLease,
) (string, error) {
	plan, err := d.reopenWorktreeProviderPlan(verdict, action)
	if err != nil {
		return "", err
	}
	d.store.MonitorWorktreeRepository(plan.repository)
	if err := d.dispatchWorktreeBeforeCreateHooks(protection.Context(), plan.repository, plan.branch, plan.startingFrom, plan.path); err != nil {
		return "", err
	}
	createdPath, createdBranch, provider, err := d.dispatchWorktreeCreateProvider(
		protection.Context(), plan.repository, plan.branch, plan.startingFrom, plan.path, false,
	)
	if err != nil {
		return "", err
	}
	if provider == "" {
		createdPath = plan.path
		mutationErr := d.runCheckoutMutation(protection.Context(), lease, checkoutKey{path: createdPath, mainRepo: plan.repository, branch: plan.branch}, gitTask{
			Kind: gitTaskWorktreeMutation, Lane: gitInteractive,
		}, func(ctx context.Context, client *attngit.Client) error {
			var createErr error
			createdBranch, createErr = mutateReopenWorktreeAdmitted(
				ctx, client, plan, action, verdict.Inspection.StaleRegistration,
			)
			return createErr
		})
		if mutationErr != nil {
			return createdPath, mutationErr
		}
	} else {
		createdPath = localMachine().canonicalize(createdPath).path
		if _, expandErr := lease.expand(protection.Context(), checkoutKey{path: createdPath, mainRepo: plan.repository, branch: createdBranch}); expandErr != nil {
			return "", expandErr
		}
	}
	d.registerCreatedWorktree(protection, plan.repository, createdPath, createdBranch, d.setupOfNewWorktree(provider))
	return createdPath, d.dispatchWorktreeAfterCreateHooks(protection.Context(), plan.repository, createdPath, createdBranch)
}

type reopenWorktreePlan struct {
	repository   string
	branch       string
	startingFrom string
	path         string
}

func (d *Daemon) reopenWorktreeProviderPlan(
	verdict *sessionReopenVerdict,
	action protocol.SessionReopenAction,
) (reopenWorktreePlan, error) {
	plan := reopenWorktreePlan{
		repository: strings.TrimSpace(verdict.Execution.RepositoryRoot),
		branch:     strings.TrimSpace(verdict.Execution.Branch),
		path:       verdict.RecreatePath,
	}
	switch action {
	case protocol.SessionReopenActionReopen, protocol.SessionReopenActionRecreateWorktreeAndReopen:
		plan.startingFrom = plan.branch
	case protocol.SessionReopenActionFetchRecreateAndReopen:
		if verdict.Inspection.Remote == "" {
			return reopenWorktreePlan{}, fmt.Errorf("no remote carries branch %s any more", plan.branch)
		}
		plan.startingFrom = verdict.Inspection.Remote + "/" + plan.branch
	default:
		return reopenWorktreePlan{}, fmt.Errorf("%q does not recreate a worktree", action)
	}
	return plan, nil
}

func mutateReopenWorktreeAdmitted(
	ctx context.Context,
	client *attngit.Client,
	plan reopenWorktreePlan,
	action protocol.SessionReopenAction,
	staleRegistration bool,
) (string, error) {
	if staleRegistration {
		registered, err := client.ObserveWorktrees(ctx, plan.repository)
		if err != nil {
			return "", fmt.Errorf("read worktrees of %s: %w", plan.repository, err)
		}
		for _, stale := range registered {
			if !stale.Prunable || strings.TrimSpace(stale.Branch) != plan.branch {
				continue
			}
			if err := client.ForgetMissingWorktree(ctx, plan.repository, stale.Path); err != nil {
				return "", fmt.Errorf("clear the stale registration of worktree %s: %w", stale.Path, err)
			}
		}
	}
	switch action {
	case protocol.SessionReopenActionReopen, protocol.SessionReopenActionRecreateWorktreeAndReopen:
		return plan.branch, client.CreateWorktreeFromBranch(ctx, plan.repository, plan.startingFrom, plan.path)
	case protocol.SessionReopenActionFetchRecreateAndReopen:
		return client.CreateWorktreeFromRemoteBranch(ctx, plan.repository, plan.startingFrom, plan.path)
	default:
		return "", fmt.Errorf("%q does not recreate a worktree", action)
	}
}

type sessionReopenPlan struct {
	SessionID       protocol.SessionID
	Start           checkout.Admission
	UserLabel       string
	ProfileID       string
	StartsLaunching bool
	LaunchPlacement launchPlacement
	Beside          *launchPlacement
}

type sessionRuntimeReopened struct {
	SessionID      protocol.SessionID
	ProfileID      string
	AlreadyRunning bool
	launch         launchCompletion
}

func (d *Daemon) reopenSessionRuntime(
	plan sessionReopenPlan,
) (*sessionRuntimeReopened, error) {
	var outcome *sessionRuntimeReopened
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		var reopenErr error
		outcome, reopenErr = d.reopenSessionRuntimeWithProtection(protection, plan)
		return reopenErr
	})
	return outcome, err
}

func (d *Daemon) reopenSessionRuntimeWithProtection(
	protection foregroundCleanupProtection,
	plan sessionReopenPlan,
) (*sessionRuntimeReopened, error) {
	if entry := d.store.SessionLedgerEntry(plan.SessionID); entry != nil && protocol.Deref(entry.Host) == "" && strings.TrimSpace(entry.Agent) != "" {
		d.awaitHarness(entry.Agent)
	}
	var outcome *sessionRuntimeReopened
	err := d.resumeAsMember(plan.SessionID, func() error {
		lifecycleLock := d.lockSessionLifecycle(plan.SessionID)
		defer lifecycleLock.unlock()
		var reopenErr error
		outcome, reopenErr = d.reopenSessionRuntimeProtected(protection, plan)
		return reopenErr
	})
	if outcome != nil {
		outcome.launch.finish()
	}
	return outcome, err
}

func (d *Daemon) reopenSessionRuntimeProtected(
	protection foregroundCleanupProtection,
	plan sessionReopenPlan,
) (*sessionRuntimeReopened, error) {
	entry := d.store.SessionLedgerEntry(plan.SessionID)
	if entry == nil {
		return nil, fmt.Errorf("session %s is not in the ledger", plan.SessionID)
	}
	priorSession := d.store.Get(plan.SessionID)
	if priorSession != nil && d.isSessionLaunching(plan.SessionID) {
		return nil, fmt.Errorf("session %s is launching", plan.SessionID)
	}
	if priorSession != nil && d.sessionHasLiveWorker(plan.SessionID) {
		return &sessionRuntimeReopened{
			SessionID: plan.SessionID, ProfileID: priorSession.ProfileID, AlreadyRunning: true,
		}, nil
	}
	intent, ok := d.store.LaunchIntent(plan.SessionID)
	if !ok {
		return nil, fmt.Errorf("session %s has no stored launch intent", plan.SessionID)
	}

	directory, err := d.admittedDirectory(plan.Start, plan.SessionID, entry.Host)
	if err != nil {
		return nil, fmt.Errorf("reopen %s: %w", plan.SessionID, err)
	}
	if strings.TrimSpace(entry.Agent) == "" {
		return nil, fmt.Errorf("session %s saved no agent to start", plan.SessionID)
	}
	profileID := strings.TrimSpace(plan.ProfileID)
	if profileID == "" {
		if profileID, err = d.store.SessionProfileID(plan.SessionID); err != nil {
			return nil, err
		}
	}
	if _, err := d.liveLaunchProfile(profileID); err != nil {
		return nil, fmt.Errorf("reopen %s: %w", plan.SessionID, err)
	}

	placement := plan.LaunchPlacement
	placement.reopen = true
	if plan.Beside != nil {
		placement = *plan.Beside
	}
	if priorSession == nil {
		closed := &protocol.Session{
			ID: plan.SessionID, Host: entry.Host, Directory: directory, Agent: entry.Agent, Kind: entry.Kind, ProfileID: profileID,
		}
		spawn, policy := d.reopeningSpawn(closed, intent, plan)
		policy.launchPlacement = &placement
		if _, _, rejection := d.prepareSpawnLocked(protection.Context(), spawn, policy); rejection != nil {
			return nil, fmt.Errorf("spawn reopened session: %w", rejection.reason())
		}
	}

	d.waitForSessionTeardown(plan.SessionID)
	phase := d.sessionPhase(protection.Context(), plan.SessionID)
	var launchCtx context.Context
	var endLaunchRun func()
	var startErr error
	if priorSession != nil && phase == sessionPhaseHidden {
		launchCtx, endLaunchRun, startErr = d.sessionLifecycles.beginAttachedRun(d.life.Context(), plan.SessionID)
	} else {
		launchCtx, endLaunchRun, startErr = d.sessionLifecycles.beginLaunch(d.life.Context(), plan.SessionID)
	}
	if startErr != nil {
		return nil, fmt.Errorf("reopen %s: %w", plan.SessionID, startErr)
	}
	finishLaunch := sync.OnceFunc(func() {
		endLaunchRun()
		d.settleLaunchPhaseAfterRun(plan.SessionID)
	})
	defer finishLaunch()

	d.store.ClearSessionIntentionalClose(plan.SessionID)

	if err := d.store.ReopenSession(plan.SessionID); err != nil {
		return nil, err
	}
	d.resolveSupervisorClose(plan.SessionID)

	session := d.store.Get(plan.SessionID)
	session.Directory = directory
	if err := d.store.AddCheckedUnlessTeardown(session, ""); err != nil {
		return nil, err
	}
	if plan.UserLabel != "" {
		if err := d.store.UpdateSessionLabel(session.ID, plan.UserLabel); err != nil {
			return nil, err
		}
	}
	if _, placed, err := d.store.SessionPlacement(session.ID); err != nil {
		return nil, err
	} else if !placed {
		if placed := d.placeLaunchedSession(session, &placement); placed.err != nil {
			return nil, placed.err
		}
	}
	spawn, policy := d.reopeningSpawn(session, intent, plan)
	policy.launchCtx = launchCtx
	policy.endLaunch = finishLaunch
	placed, rejection := d.runSpawnPipelineLocked(protection, spawn, policy)
	if rejection != nil {
		return nil, fmt.Errorf("spawn reopened session: %w", rejection.reason())
	}
	if session := d.store.Get(plan.SessionID); session == nil {
		return nil, fmt.Errorf("reopened session was not persisted")
	}
	d.logf("reopen: session %s is back in %s in profile %s", plan.SessionID, directory, profileID)
	return &sessionRuntimeReopened{SessionID: plan.SessionID, ProfileID: profileID, launch: placed.launch}, nil
}

func (d *Daemon) reopeningSpawn(session *protocol.Session, intent store.LaunchIntent, plan sessionReopenPlan) (*protocol.SpawnSessionMessage, internalSpawnPolicy) {
	spawn, policy := buildStoredIntentSpawn(session, intent, plan.Start, 80, 24)
	policy.fromLedger = true
	policy.startsLaunching = plan.StartsLaunching
	if resumeID := strings.TrimSpace(d.store.GetResumeSessionID(session.ID)); resumeID != "" {
		spawn.ResumeSessionID = protocol.Ptr(resumeID)
	}
	return spawn, policy
}

func (d *Daemon) admitSessionDirectory(ctx context.Context, sessionID protocol.SessionID, directory string) (checkout.Admission, error) {
	var entry *protocol.SessionLedgerEntry
	if pid, ok := d.knownSessionProfile(sessionID); ok {
		entry = d.profileStore(pid).SessionLedgerEntry(sessionID)
	}
	if entry == nil {
		return checkout.Admission{}, fmt.Errorf("session %s is not in the ledger", sessionID)
	}
	if strings.TrimSpace(directory) == "" {
		directory = entry.Directory
	}
	return d.admitPresent(ctx, sessionID, entry.Host, directory)
}

func (d *Daemon) handleSessionReopen(conn net.Conn, msg *protocol.SessionReopenMessage) {
	action := protocol.SessionReopenAction("")
	if msg.Action != nil {
		action = *msg.Action
	}
	outcome, err := d.reopenSession(msg.SessionID, action, nil)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, SessionReopenResult: sessionReopenResult(outcome)})
}

func sessionReopenResult(outcome *sessionReopenOutcome) *protocol.SessionReopenResult {
	result := &protocol.SessionReopenResult{
		SessionID: outcome.SessionID,
		ProfileID: outcome.ProfileID,
		Directory: outcome.Directory,
		Action:    outcome.Action,
	}
	if outcome.AlreadyRunning {
		result.AlreadyRunning = protocol.Ptr(true)
	}
	if outcome.WorktreeCreated != "" {
		result.WorktreeCreated = protocol.Ptr(outcome.WorktreeCreated)
	}
	return result
}
