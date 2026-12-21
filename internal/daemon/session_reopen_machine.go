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
	if strings.TrimSpace(msg.Target.Cwd) != "" && d.checkoutCoord.coveringRestore(msg.Target.Cwd) != nil {
		verdict.DirectoryState = directoryMissing
		verdict.directory = checkout.Decide(protocol.CheckoutInspection{Cwd: msg.Target.Cwd}, nil)
		conversation, conversationReason := d.reopenConversation(verdict.Execution, verdict.Kind, verdict.Resume, verdict.directory)
		if !msg.HasLaunchIntent {
			conversation = false
			conversationReason = fmt.Sprintf("session %s has no saved launch contract, so its exact agent configuration cannot be restored", verdict.SessionID)
		}
		if !conversation {
			verdict.Reason = conversationReason
			return verdict, nil
		}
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
		var hadSaved bool
		var root string
		for {
			restoreKey := normalizeCheckoutKey(checkoutKey{
				path:     msg.Target.Cwd,
				mainRepo: msg.Target.Repository,
				branch:   msg.Target.Branch,
			}).merge(d.sharedCheckoutKey(protection.Context(), msg.Target.Cwd))
			if err := d.checkoutCoord.awaitRestore(protection.Context(), restoreKey); err != nil {
				return err
			}
			decided, err := d.decideReopenHere(protection.Context(), protocol.ReopenInspectMessage{Target: msg.Target, HasLaunchIntent: true})
			if err != nil {
				return err
			}
			if decided.pending != "" {
				if d.checkoutCoord.coveringRestore(msg.Target.Cwd) != nil {
					continue
				}
				return errors.New(decided.pending)
			}
			if decided.DirectoryState == directoryPresent {
				result = protocol.ReopenWorktreeResult{Cwd: msg.Target.Cwd}
				return nil
			}
			if msg.Action == protocol.SessionReopenActionReopen {
				if !decided.Reopenable || decided.DirectoryState != directoryMissing {
					result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, decided.Reason))}
					return nil
				}
			} else if decided.saved != nil || !decided.offers(msg.Action) {
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back with %s: %s", msg.Target.SessionID, msg.Action, decided.Reason))}
				return nil
			}
			verdict.RecreatePath = decided.RecreatePath
			verdict.Inspection = decided.Inspection
			hadSaved = decided.saved != nil
			root = verdict.RecreatePath
			if decided.saved != nil {
				root = decided.saved.Path
			}
			break
		}
		verdict.Execution.RepositorySubdir = subdirWithin(verdict.RecreatePath, verdict.Execution.Cwd)
		pausepoint.At(pausepoint.WorktreeReturnClaiming)
		lease, err := d.checkoutCoord.acquireExclusive(protection.Context(), checkoutKey{path: root, extraPath: verdict.RecreatePath, mainRepo: verdict.Execution.RepositoryRoot, branch: verdict.Execution.Branch}, checkoutLeaseRestoring)
		if err != nil {
			return err
		}
		defer lease.release()
		if err := d.requireFinishedCheckoutClaimed(msg.Target.Cwd); err != nil {
			return err
		}
		if checkout.Local(msg.Target.Cwd).Present() {
			result = protocol.ReopenWorktreeResult{Cwd: msg.Target.Cwd}
			return nil
		}
		pending, conflict, err := d.prepareRestorePathClaimed(root)
		if err != nil {
			return err
		}
		if pending != "" {
			return errors.New(pending)
		}
		if conflict != "" {
			result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, conflict))}
			return nil
		}
		back, err := d.savedReturnForClaimed(verdict.Execution.RepositoryRoot, root, verdict.Execution.Branch)
		if err != nil {
			return err
		}
		if back.pending != "" {
			return errors.New(back.pending)
		}
		if back.refuse != "" {
			result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, back.refuse))}
			return nil
		}
		var saved *store.SavedCheckout
		if back.row != nil {
			if msg.Action != protocol.SessionReopenActionReopen {
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back with %s: attn holds saved work there", msg.Target.SessionID, msg.Action))}
				return nil
			}
			occupant, err := d.checkoutOfBranch(protection.Context(), *back.row)
			if err != nil {
				return err
			}
			if occupant != "" {
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: branch %s is checked out at %s", msg.Target.SessionID, back.row.Branch, occupant))}
				return nil
			}
			moved, err := d.checkSavedTip(protection.Context(), *back.row)
			if err != nil {
				return err
			}
			if moved != "" {
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, moved))}
				return nil
			}
			saved = back.row
		} else {
			fresh, err := d.scheduledReopenGit().BranchAvailability(protection.Context(), verdict.Execution.RepositoryRoot, verdict.Execution.Branch)
			if err != nil {
				return err
			}
			if fresh.RepoMissing || fresh.State == branchStateGone || fresh.AlreadyCheckedOut ||
				(msg.Action != protocol.SessionReopenActionFetchRecreateAndReopen && fresh.State != branchStateLocal) ||
				(msg.Action == protocol.SessionReopenActionFetchRecreateAndReopen && fresh.Remote == "") {
				reason := fmt.Sprintf("branch %s is no longer available", verdict.Execution.Branch)
				if hadSaved {
					reason = "its saved checkout is no longer available"
				}
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, reason))}
				return nil
			}
			if head, taken := d.otherHeadRegisteredAt(verdict.Execution, fresh, root); taken {
				result = protocol.ReopenWorktreeResult{Refused: protocol.Ptr(fmt.Sprintf("the worktree of session %s cannot come back: git still has a worktree on %s registered at %s", msg.Target.SessionID, head, root))}
				return nil
			}
			verdict.Inspection = fresh
		}
		var path string
		if saved != nil {
			path, err = saved.Path, d.restoreSavedCheckout(protection, *saved, lease)
		} else {
			path, err = d.recreateReopenWorktreeProtected(protection, &verdict, msg.Action, lease)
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
