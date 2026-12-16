package daemon

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) newMachineReopenVerdict(target protocol.ReopenTarget) sessionReopenVerdict {
	return sessionReopenVerdict{
		SessionID:      target.SessionID,
		Kind:           target.Kind,
		Execution:      garden.Execution{SessionID: target.SessionID, Machine: protocol.Ptr(d.store.MachineID()), Cwd: target.Cwd, Agent: target.Agent, Branch: target.Branch, RepositoryRoot: target.Repository, RepositorySubdir: target.RepositorySubdir},
		Resume:         target.Conversation,
		DirectoryState: directoryUnknown,
	}
}

func (d *Daemon) inspectReopenHere(ctx context.Context, msg protocol.ReopenInspectMessage) (protocol.ReopenInspection, error) {
	verdict, err := d.decideReopenHere(ctx, msg)
	if err != nil {
		return protocol.ReopenInspection{}, err
	}
	return protocol.ReopenInspection{Verdict: *verdict.toProtocol(), RecreatePath: verdict.RecreatePath, Remote: verdict.Inspection.Remote, StaleRegistration: verdict.Inspection.StaleRegistration}, nil
}

func (d *Daemon) decideReopenHere(ctx context.Context, msg protocol.ReopenInspectMessage) (sessionReopenVerdict, error) {
	verdict := d.newMachineReopenVerdict(msg.Target)
	verdict.BranchMerged = msg.BranchMerged
	if strings.TrimSpace(msg.Target.Cwd) != "" && d.comingBack.covering(msg.Target.Cwd) != nil {
		verdict.DirectoryState = directoryMissing
		verdict.pending = fmt.Sprintf("attn is putting the worktree of %s back now", msg.Target.Cwd)
		verdict.Reopenable = true
		verdict.Warning = verdict.pending
		verdict.Actions = []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}
		return verdict, nil
	}
	if strings.TrimSpace(msg.Target.Cwd) != "" {
		verdict.directory = checkout.Decide(d.inspectCheckout(ctx, protocol.CheckoutInspectMessage{Cwd: msg.Target.Cwd}))
		var unfinished *unfinishedCheckoutError
		switch directory := verdict.directory; {
		case errors.As(directory.Err(), &unfinished):
			verdict.DirectoryState = directoryUnavailable
			verdict.Reason = unfinished.Error()
		case directory.Err() != nil:
			verdict.DirectoryState = directoryUnavailable
			verdict.Reason = fmt.Sprintf("its directory cannot be opened: %v", directory.Err())
		case directory.Missing():
			verdict.DirectoryState = directoryMissing
		case !directory.Present():
			verdict.DirectoryState = directoryUnavailable
		default:
			verdict.DirectoryState = directoryPresent
			if current, saved := strings.TrimSpace(directory.Inspection().Branch), strings.TrimSpace(msg.Target.Branch); current != "" && saved != "" && current != saved {
				verdict.Warning = fmt.Sprintf("it is on branch %s now; the session ran on %s", current, saved)
			}
		}
	}
	err := d.decideReopenPlace(ctx, &verdict, msg.HasLaunchIntent, d.scheduledReopenGit())
	return verdict, err
}

func (d *Daemon) recreateReopenHere(ctx context.Context, msg protocol.ReopenWorktreeMessage) (result protocol.ReopenWorktreeResult, err error) {
	pausepoint.At(pausepoint.WorktreeReturnStarting)
	defer func() { pausepoint.Done(pausepoint.WorktreeReturnFinished, err) }()
	verdict := d.newMachineReopenVerdict(msg.Target)
	verdict.RecreatePath = msg.RecreatePath
	verdict.Inspection = branchInspection{Remote: msg.Remote, StaleRegistration: msg.StaleRegistration}
	err = d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.WithoutCancel(ctx), func(protection foregroundCleanupProtection) error {
		if err := d.comingBack.await(protection.Context(), msg.Target.Cwd); err != nil {
			return err
		}
		var saved *store.SavedCheckout
		if msg.Action == protocol.SessionReopenActionReopen {
			decided, err := d.decideReopenHere(protection.Context(), protocol.ReopenInspectMessage{Target: msg.Target, HasLaunchIntent: true})
			if err != nil {
				return err
			}
			if decided.pending != "" {
				return errors.New(decided.pending)
			}
			if decided.DirectoryState == directoryPresent {
				result = protocol.ReopenWorktreeResult{Cwd: msg.Target.Cwd}
				return nil
			}
			if !decided.Reopenable || decided.DirectoryState != directoryMissing {
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, decided.Reason))}
				return nil
			}
			verdict.RecreatePath, verdict.Inspection.StaleRegistration, saved = decided.RecreatePath, decided.Inspection.StaleRegistration, decided.saved
		} else if decided, err := d.decideReopenHere(protection.Context(), protocol.ReopenInspectMessage{Target: msg.Target, HasLaunchIntent: true}); err != nil {
			return err
		} else if decided.saved != nil || !decided.offers(msg.Action) {
			result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back with %s: %s", msg.Target.SessionID, msg.Action, decided.Reason))}
			return nil
		}
		verdict.Execution.RepositorySubdir = subdirWithin(verdict.RecreatePath, verdict.Execution.Cwd)
		root := verdict.RecreatePath
		if saved != nil {
			root = saved.Path
		}
		release, err := d.comingBack.claim(protection.Context(), root)
		if err != nil {
			return err
		}
		defer release()
		if checkout.Local(msg.Target.Cwd).Present() {
			result = protocol.ReopenWorktreeResult{Cwd: msg.Target.Cwd}
			return nil
		}
		var path string
		if saved != nil {
			path, err = saved.Path, d.restoreSavedCheckout(protection, *saved)
		} else {
			path, err = d.recreateReopenWorktreeProtected(protection, &verdict, msg.Action)
		}
		if err != nil {
			return err
		}
		execution := verdict.Execution
		if execution.Cwd, err = reopenDirectoryInsideWorktree(path, execution, msg.Action != protocol.SessionReopenActionReopen); err != nil {
			return err
		}
		directory := checkout.Local(execution.Cwd)
		if available, reason := d.reopenConversation(execution, verdict.Kind, verdict.Resume, directory); !available {
			return fmt.Errorf("cannot reopen after restoring the worktree: %s", reason)
		}
		result = protocol.ReopenWorktreeResult{Path: path, Cwd: execution.Cwd}
		return nil
	})
	return result, err
}
