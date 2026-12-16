package daemon

import (
	"context"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type seedResumeOutcome struct {
	SessionID      protocol.SessionID
	ProfileID      string
	AlreadyRunning bool
}

func (d *Daemon) resumeSeed(
	seedID string,
	by who.Actor,
) (*seedResumeOutcome, error) {
	var outcome *seedResumeOutcome
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		var resumeErr error
		outcome, resumeErr = d.resumeSeedProtected(protection, seedID, by)
		return resumeErr
	})
	return outcome, err
}

func (d *Daemon) resumeSeedProtected(
	protection foregroundCleanupProtection,
	seedID string,
	by who.Actor,
) (*seedResumeOutcome, error) {
	seedID = strings.TrimSpace(seedID)
	if seedID == "" {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "seed_id is required")
	}
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return nil, err
	}
	if garden.Closed(seed.Status) {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "%s is %s; replant it before resuming its agent", seed.ID, seed.Status)
	}
	return d.resumeSeedTender(protection, seed, tenderResumeCause{
		by: by,
		tend: func(claimant who.Party, actor who.Actor) error {
			_, _, _, err := d.applySeedTransitionDetailedAsAtRevisionProtected(protection,
				seedID, garden.VerbTend, garden.Ask{Actor: actor, Claimant: claimant}, "", 0)
			return err
		},
	})
}

type tenderResumeCause struct {
	by   who.Actor
	tend func(claimant who.Party, actor who.Actor) error
	mail bool
}

type tenderResumeBlocked struct{ err error }

func (e tenderResumeBlocked) Error() string { return e.err.Error() }
func (e tenderResumeBlocked) Unwrap() error { return e.err }

type continuationDirectoryUnchecked struct{ err error }

func (e continuationDirectoryUnchecked) Error() string { return e.err.Error() }

func (e continuationDirectoryUnchecked) Unwrap() error { return e.err }

type continuationNotAdmitted struct{ err error }

func (e continuationNotAdmitted) Error() string { return e.err.Error() }
func (e continuationNotAdmitted) Unwrap() error { return e.err }

type continuationReturning struct{ back worktreeReturn }

func (e continuationReturning) Error() string {
	return fmt.Sprintf("the worktree of session %s is coming back at %s", e.back.target.SessionID, e.back.target.Cwd)
}

func blockedResume(err error) error { return tenderResumeBlocked{err: err} }

func (d *Daemon) resumeSeedTender(protection foregroundCleanupProtection, seed garden.Seed, cause tenderResumeCause) (*seedResumeOutcome, error) {
	return d.resumeFromContinuation(protection, seed, d.continuationOnItsMachine(seed), cause)
}

type admittedContinuation struct {
	member    *who.MemberKey
	sessionID protocol.SessionID
	running   *protocol.Session
	profileID string
	start     checkout.Admission
}

func (d *Daemon) resumeFromContinuation(protection foregroundCleanupProtection, seed garden.Seed, continuation *seedContinuation, cause tenderResumeCause) (*seedResumeOutcome, error) {
	admitted, err := d.admitContinuation(protection.Context(), seed, continuation, cause.mail)
	if err != nil {
		return nil, err
	}
	return d.resumeAdmittedContinuation(protection, seed, admitted, cause)
}

func (d *Daemon) admitContinuation(ctx context.Context, seed garden.Seed, continuation *seedContinuation, mail bool) (admittedContinuation, error) {
	var executed protocol.SessionID
	if continuation != nil {
		executed = continuation.Execution.SessionID
	}
	if key, member := d.seedResumeMember(seed, executed); member {
		return admittedContinuation{member: &key}, nil
	}
	if reason := d.continuationMismatch(seed, continuation, mail); reason != "" {
		return admittedContinuation{}, blockedResume(protocol.Refuse(protocol.RefusalWrongState, "%s", reason))
	}
	sessionID := protocol.TrimID(continuation.Execution.SessionID)
	if existing := d.store.Get(sessionID); existing != nil && d.sessionHasLiveWorker(sessionID) {
		return admittedContinuation{sessionID: sessionID, running: existing}, nil
	}
	profileID, reason := d.reopenBlock(seed, continuation)
	if reason != "" {
		refusal := protocol.Refuse(protocol.RefusalWrongState, "%s", reason)
		if !continuation.ResumeAvailable && continuation.ResumeCheckFailed {
			if continuation.DirectoryState == directoryUnavailable {
				return admittedContinuation{}, continuationDirectoryUnchecked{err: refusal}
			}
			return admittedContinuation{}, refusal
		}
		return admittedContinuation{}, blockedResume(refusal)
	}
	cwd := continuation.Execution.Cwd
	comingBack := continuation.Outpost == "" && d.worktreeClaims.coveringRestore(cwd) != nil
	if continuation.DirectoryState == directoryMissing || (mail && comingBack) {
		back := d.executionReturn(continuation.Execution, continuation.Resume)
		if mail {
			return admittedContinuation{}, continuationReturning{back: back}
		}
		returned, err := d.returnToWorktree(ctx, back)
		if err != nil {
			return admittedContinuation{}, continuationNotAdmitted{err: err}
		}
		cwd = returned.Cwd
	}
	start, err := d.admitSessionDirectory(ctx, sessionID, cwd)
	if err != nil {
		return admittedContinuation{}, continuationNotAdmitted{err: err}
	}
	return admittedContinuation{sessionID: sessionID, profileID: profileID, start: start}, nil
}

func (d *Daemon) resumeAdmittedContinuation(protection foregroundCleanupProtection, seed garden.Seed, admitted admittedContinuation, cause tenderResumeCause) (*seedResumeOutcome, error) {
	if admitted.member != nil {
		return d.resumeMemberSeed(seed, *admitted.member, cause.by, cause.tend, seed.Tender.IsZero())
	}
	actor := who.Session(admitted.sessionID)
	if err := cause.tend(actor, actor.Actor()); err != nil {
		return nil, err
	}
	if existing := admitted.running; existing != nil {
		return &seedResumeOutcome{
			SessionID: existing.ID, ProfileID: existing.ProfileID, AlreadyRunning: true,
		}, nil
	}
	reopened, err := d.reopenSessionRuntimeWithProtection(protection, sessionReopenPlan{
		SessionID:       admitted.sessionID,
		Start:           admitted.start,
		UserLabel:       seed.Title,
		ProfileID:       admitted.profileID,
		StartsLaunching: cause.mail,
	})
	if err != nil {
		return nil, err
	}
	d.logf("resume: reopened seed %q as session %s", seed.ID, admitted.sessionID)
	return &seedResumeOutcome{SessionID: reopened.SessionID, ProfileID: reopened.ProfileID}, nil
}

func (d *Daemon) continuationMismatch(seed garden.Seed, continuation *seedContinuation, mail bool) string {
	if continuation == nil {
		if !seed.Tender.IsZero() {
			return fmt.Sprintf("%s was tended by %s, but no continuation was saved", seed.ID, d.partyName(seed.Tender))
		}
		return fmt.Sprintf("%s has no agent conversation to resume", seed.ID)
	}
	sessionID := protocol.TrimID(continuation.Execution.SessionID)
	if sessionID == "" {
		return fmt.Sprintf("%s has no agent conversation to resume", seed.ID)
	}
	if tender, _ := seed.Tender.Session(); mail && tender != sessionID {
		return fmt.Sprintf("%s names session %s as its tender, but its saved conversation is session %s's; resume it from the Garden to choose", seed.ID, shortSessionID(tender), shortSessionID(sessionID))
	}
	if existing := d.store.Get(sessionID); existing != nil && existing.ProfileID != seed.ProfileID {
		owner, _ := d.store.GetProfile(seed.ProfileID)
		caller, _ := d.store.GetProfile(existing.ProfileID)
		return fmt.Sprintf("seed %s belongs to profile %q; its previous agent now belongs to profile %q: hand the seed to a new agent in its own profile", seed.ID, owner.Name, caller.Name)
	}
	return ""
}

func (d *Daemon) reopenBlock(seed garden.Seed, continuation *seedContinuation) (profileID, reason string) {
	if !continuation.ResumeAvailable {
		reason := strings.TrimSpace(continuation.ResumeReason)
		if reason == "" {
			reason = "the original conversation is unavailable"
		}
		return "", fmt.Sprintf("%s cannot resume: %s", seed.ID, reason)
	}
	recorded := sessionReopenVerdict{SessionID: protocol.TrimID(continuation.Execution.SessionID)}
	d.planReopenProfile(&recorded)
	if recorded.ProfileDeleted {
		return "", fmt.Sprintf("%s cannot resume: its profile was deleted", seed.ID)
	}
	if recorded.ProfileID != seed.ProfileID {
		owner, _ := d.store.GetProfile(seed.ProfileID)
		target, _ := d.store.GetProfile(recorded.ProfileID)
		return "", fmt.Sprintf("seed %s belongs to profile %q; its conversation would reopen in profile %q: hand the seed to a new agent in its own profile", seed.ID, owner.Name, target.Name)
	}
	return recorded.ProfileID, ""
}

func (d *Daemon) seedResumeMember(seed garden.Seed, executed protocol.SessionID) (who.MemberKey, bool) {
	if key, member := seed.Tender.Member(); member {
		return key, true
	}
	if !seed.Tender.IsZero() || protocol.TrimID(executed) == "" {
		return who.MemberKey{}, false
	}
	entry := d.store.SessionLedgerEntry(executed)
	if entry == nil {
		return who.MemberKey{}, false
	}
	key, err := who.ParseMemberKey(protocol.Deref(entry.MemberKey))
	return key, err == nil
}

func (d *Daemon) resumeMemberSeed(
	seed garden.Seed, key who.MemberKey, by who.Actor, tend func(who.Party, who.Actor) error, claim bool,
) (*seedResumeOutcome, error) {
	if retired, ok := d.retiredCrewMember(key.String()); ok {
		return nil, blockedResume(retiredMemberError(retired))
	}
	if claim {
		if err := tend(who.Member(key), by); err != nil {
			return nil, err
		}
	}
	started, err := d.crewStart(key.String(), "")
	if err != nil {
		return nil, err
	}
	profileID := started.ProfileID
	if profileID == "" {
		profileID = seed.ProfileID
	}
	return &seedResumeOutcome{SessionID: started.SessionID, ProfileID: profileID, AlreadyRunning: started.AlreadyInSession}, nil
}

func (d *Daemon) handleSeedResume(client *wsClient, msg *protocol.SeedResumeMessage) {
	requestID := protocol.Deref(msg.RequestID)
	outcome, err := d.resumeSeed(msg.SeedID, client.caller)
	response := protocol.SeedResumeResultMessage{
		Event:     protocol.EventSeedResumeResult,
		RequestID: requestID,
		Success:   err == nil,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	} else {
		response.SessionID = protocol.Ptr(outcome.SessionID)
		response.ProfileID = protocol.Ptr(outcome.ProfileID)
		if outcome.AlreadyRunning {
			response.AlreadyRunning = protocol.Ptr(true)
		}
	}
	d.sendToClient(client, response)
}
