package daemon

import (
	"context"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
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
	verdict := d.newMachineReopenVerdict(msg.Target)
	verdict.BranchMerged = msg.BranchMerged
	if strings.TrimSpace(msg.Target.Cwd) != "" {
		verdict.directory = checkout.Decide(d.inspectCheckout(ctx, protocol.CheckoutInspectMessage{Cwd: msg.Target.Cwd}))
		switch directory := verdict.directory; {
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
	if err := d.decideReopenPlace(ctx, &verdict, msg.HasLaunchIntent, d.scheduledReopenGit()); err != nil {
		return protocol.ReopenInspection{}, err
	}
	return protocol.ReopenInspection{Verdict: *verdict.toProtocol(), RecreatePath: verdict.RecreatePath, Remote: verdict.Inspection.Remote, StaleRegistration: verdict.Inspection.StaleRegistration}, nil
}

func (d *Daemon) recreateReopenHere(ctx context.Context, msg protocol.ReopenWorktreeMessage) (protocol.ReopenWorktreeResult, error) {
	verdict := d.newMachineReopenVerdict(msg.Target)
	verdict.RecreatePath = msg.RecreatePath
	verdict.Inspection = branchInspection{Remote: msg.Remote, StaleRegistration: msg.StaleRegistration}
	var result protocol.ReopenWorktreeResult
	err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(ctx, func(protection foregroundCleanupProtection) error {
		if msg.Action == protocol.SessionReopenActionReopen {
			inspection, err := d.inspectReopenHere(protection.Context(), protocol.ReopenInspectMessage{Target: msg.Target, HasLaunchIntent: true})
			if err != nil {
				return err
			}
			if inspection.Verdict.DirectoryState == directoryPresent {
				result = protocol.ReopenWorktreeResult{Cwd: msg.Target.Cwd}
				return nil
			}
			if !inspection.Verdict.Reopenable || inspection.Verdict.DirectoryState != directoryMissing {
				return fmt.Errorf("the worktree of session %s cannot come back: %s", msg.Target.SessionID, protocol.Deref(inspection.Verdict.Reason))
			}
			verdict.RecreatePath, verdict.Inspection.StaleRegistration = inspection.RecreatePath, inspection.StaleRegistration
		}
		verdict.Execution.RepositorySubdir = subdirWithin(verdict.RecreatePath, verdict.Execution.Cwd)
		path, err := d.recreateReopenWorktreeProtected(protection, &verdict, msg.Action)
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
