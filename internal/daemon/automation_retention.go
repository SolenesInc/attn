package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/store"
)

const (
	automationRetentionSweepKind            = "automation_retention_sweep"
	defaultAutomationRetentionKeep          = 200
	defaultAutomationRetentionMinAge        = 14 * 24 * time.Hour
	defaultAutomationRetentionSweepInterval = time.Hour
)

func automationRetentionKeep() int {
	if v := strings.TrimSpace(os.Getenv("ATTN_AUTOMATION_RETENTION_KEEP")); v != "" {
		if n, err := strconv.Atoi(v); err == nil && n >= 0 {
			return n
		}
	}
	return defaultAutomationRetentionKeep
}

func automationRetentionMinAge() time.Duration {
	if v := strings.TrimSpace(os.Getenv("ATTN_AUTOMATION_RETENTION_MIN_AGE")); v != "" {
		if dur, err := time.ParseDuration(v); err == nil && dur >= 0 {
			return dur
		}
	}
	return defaultAutomationRetentionMinAge
}

func automationRetentionSweepInterval() time.Duration {
	if v := strings.TrimSpace(os.Getenv("ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL")); v != "" {
		if dur, err := time.ParseDuration(v); err == nil && dur > 0 {
			return dur
		}
	}
	return defaultAutomationRetentionSweepInterval
}

func (d *Daemon) registerAutomationRetentionCron(runner *jobs.Runner) {
	if err := runner.RegisterCron(
		automationRetentionSweepKind,
		automationRetentionSweepInterval(),
		d.automationRetentionSweepHandler,
		jobs.HandlerConfig{},
	); err != nil {
		d.logf("automation retention sweep: register tick: %v", err)
	}
}

func (d *Daemon) automationRetentionSweepHandler(context.Context, *jobs.Job) (any, error) {
	d.automationRetentionSweepPass(d.clock.Now())
	return nil, nil
}

func (d *Daemon) automationRetentionSweepPass(now time.Time) {
	if d.store == nil {
		return
	}
	ids, err := d.store.ListAutomationDefinitionIDsIncludingDeleted()
	if err != nil {
		d.logf("automation retention sweep: list definitions: %v", err)
		return
	}
	keep := automationRetentionKeep()
	cutoff := now.Add(-automationRetentionMinAge())
	expired, err := d.store.ListExpiredAutomationDefinitionIDs(cutoff)
	if err != nil {
		d.logf("automation retention sweep: list removed definitions: %v", err)
		return
	}
	pruned, keptDirty, boundThread := 0, 0, 0
	for _, defID := range ids {
		var candidates []store.AutomationRun
		if slices.Contains(expired, defID) {
			if err := d.closeRemovedRoutineChat(defID); err != nil {
				d.logf("automation retention sweep: close the routine chat of %d: %v", defID, err)
				continue
			}
			candidates, err = d.store.ListTerminalAutomationRuns(defID)
		} else {
			candidates, err = d.store.ListPrunableAutomationRuns(defID, keep, cutoff)
		}
		if err != nil {
			d.logf("automation retention sweep: list prunable runs for %d: %v", defID, err)
			continue
		}
		for _, run := range candidates {
			block, err := d.automationRunCleanupSafety(run)
			if err != nil {
				d.logf("automation retention sweep: run %s: %v", run.ID, err)
				continue
			}
			switch block {
			case automationRunCleanupLiveSession:
				continue
			case automationRunCleanupBoundThread:
				boundThread++
				continue
			case automationRunCleanupDirtyWorktree:
				keptDirty++
				d.logf("automation retention sweep: keeping run %s (dirty worktree)", run.ID)
				continue
			}
			if err := d.removeAutomationRunWorktree(run); err != nil {
				d.logf("automation retention sweep: remove worktree for run %s: %v", run.ID, err)
				continue
			}
			if err := d.removeAutomationOccurrenceArtifact(run.ID); err != nil {
				d.logf("automation retention sweep: remove occurrence artifact for run %s: %v", run.ID, err)
				continue
			}
			if err := d.store.DeleteAutomationRun(run.ID); err != nil {
				d.logf("automation retention sweep: delete run %s: %v", run.ID, err)
				continue
			}
			pruned++
		}
	}
	for _, defID := range expired {
		if err := d.store.DeleteExpiredAutomationDefinition(defID, cutoff); err != nil {
			d.logf("automation retention sweep: delete removed definition %d: %v", defID, err)
		}
	}
	if pruned > 0 || keptDirty > 0 || boundThread > 0 {
		d.logf("automation retention sweep: pruned %d run(s), kept %d dirty, %d bound to a live thread", pruned, keptDirty, boundThread)
	}
}

type automationRunCleanupBlock int

const (
	automationRunCleanupOK automationRunCleanupBlock = iota
	automationRunCleanupLiveSession
	automationRunCleanupBoundThread
	automationRunCleanupDirtyWorktree
)

func (d *Daemon) automationRunCleanupSafety(run store.AutomationRun) (automationRunCleanupBlock, error) {
	if block, err := d.automationRunActivityBlock(run); err != nil || block != automationRunCleanupOK {
		return block, err
	}
	worktree, err := automationRunWorktreePath(run)
	if err != nil {
		return automationRunCleanupOK, err
	}
	if worktree == "" {
		return automationRunCleanupOK, nil
	}
	if _, statErr := os.Stat(worktree); statErr != nil {
		if errors.Is(statErr, os.ErrNotExist) {
			return automationRunCleanupOK, nil
		}
		return automationRunCleanupOK, statErr
	}
	clean, err := gitValue(context.Background(), d.gitExecution(), gitTask{Kind: gitTaskAutomation, Lane: gitDeferred}, func(ctx context.Context, client *git.Client) (bool, error) {
		return client.IsWorktreeClean(ctx, worktree)
	})
	if err != nil {
		return automationRunCleanupOK, err
	}
	if !clean {
		return automationRunCleanupDirtyWorktree, nil
	}
	return automationRunCleanupOK, nil
}

func (d *Daemon) automationRunActivityBlock(run store.AutomationRun) (automationRunCleanupBlock, error) {
	if run.SessionID == "" {
		return automationRunCleanupOK, nil
	}
	var snapshot automation.Snapshot
	if err := json.Unmarshal([]byte(run.SnapshotJSON), &snapshot); err != nil {
		return automationRunCleanupOK, fmt.Errorf("automation run %s snapshot: %w", run.ID, err)
	}
	if snapshot.Bot != "" {
		return automationRunCleanupOK, nil
	}
	if d.store.Get(run.SessionID) != nil {
		return automationRunCleanupLiveSession, nil
	}
	bound, err := d.store.AutomationSessionHasContinuityBinding(run.SessionID)
	if err != nil {
		return automationRunCleanupOK, err
	}
	if bound {
		return automationRunCleanupBoundThread, nil
	}
	return automationRunCleanupOK, nil
}

func (d *Daemon) requireAutomationRunStillInactive(run store.AutomationRun) error {
	block, err := d.automationRunActivityBlock(run)
	if err != nil {
		return err
	}
	if block != automationRunCleanupOK {
		return errAutomaticWorktreeCleanupPreempted
	}
	return nil
}

func automationRunWorktreePath(run store.AutomationRun) (string, error) {
	if strings.TrimSpace(run.ResolvedLocationJSON) == "" {
		return "", nil
	}
	var resolved automation.ResolvedLocation
	if err := json.Unmarshal([]byte(run.ResolvedLocationJSON), &resolved); err != nil {
		return "", fmt.Errorf("automation run %s resolved location: %w", run.ID, err)
	}
	return resolved.Worktree, nil
}

func (d *Daemon) removeAutomationRunWorktree(run store.AutomationRun) error {
	if strings.TrimSpace(run.ResolvedLocationJSON) == "" {
		return nil
	}
	var resolved automation.ResolvedLocation
	if err := json.Unmarshal([]byte(run.ResolvedLocationJSON), &resolved); err != nil {
		return fmt.Errorf("automation run %s resolved location: %w", run.ID, err)
	}
	if resolved.Worktree == "" {
		return nil
	}
	return d.worktreeMaintenance.TryAutomaticRemoval(context.Background(), func(protection automaticWorktreeCleanupProtection) error {
		path := localMachine().canonicalize(resolved.Worktree).path
		key := d.checkoutKeyForPath(path)
		if key.mainRepo == "" && resolved.MainRepository != "" {
			key.mainRepo = resolved.MainRepository
		}
		lease, err := d.checkoutCoord.acquireExclusive(protection.Context(), key, checkoutLeaseRemoving)
		if err != nil {
			return err
		}
		defer lease.release()
		var target checkoutKey
		for {
			if err := d.requireAutomationRunStillInactive(run); err != nil {
				return err
			}
			if err := d.requireFinishedCheckoutClaimed(path); err != nil {
				return err
			}
			if _, err := os.Stat(path); err != nil {
				if errors.Is(err, os.ErrNotExist) {
					return nil
				}
				return err
			}
			next := key
			if wt := d.store.GetWorktree(path); wt != nil {
				next.mainRepo, next.branch = wt.MainRepo, wt.Branch
			} else if wt := d.readWorktreeFromGit(protection.Context(), path); wt != nil {
				next.mainRepo, next.branch = wt.MainRepo, wt.Branch
			}
			waited, expandErr := lease.expand(protection.Context(), next)
			if expandErr != nil {
				return expandErr
			}
			if waited {
				continue
			}
			target = next
			break
		}
		gatedDelete := gitTask{Kind: gitTaskAutomation, Lane: gitInteractive}
		return d.runCheckoutMutation(protection.Context(), lease, target, gatedDelete, func(ctx context.Context, client *git.Client) error {
			return client.DeleteWorktree(ctx, resolved.MainRepository, path, false)
		})
	})
}

func (d *Daemon) removeAutomationOccurrenceArtifact(runID string) error {
	root := strings.TrimSpace(d.dataRoot)
	if root == "" {
		root = filepath.Dir(d.socketPath)
	}
	path := filepath.Join(root, "automation", "occurrences", runID+".json")
	if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

func (d *Daemon) automationCleanup(ctx context.Context, scope string, id int) (cleaned, keptDirty, keptActive []string, err error) {
	if err := ctx.Err(); err != nil {
		return nil, nil, nil, fmt.Errorf("deadline exceeded waiting to run automation cleanup: %w", err)
	}
	definition, err := d.profileStore(scope).GetAutomationDefinitionIncludingDeleted(id)
	if err != nil {
		return nil, nil, nil, err
	}
	if definition == nil {
		return nil, nil, nil, fmt.Errorf("automation %d not found", id)
	}
	runs, err := d.store.ListTerminalAutomationRuns(id)
	if err != nil {
		return nil, nil, nil, err
	}
	for _, run := range runs {
		worktree, werr := automationRunWorktreePath(run)
		if werr != nil {
			d.logf("automation cleanup %d: run %s: %v", id, run.ID, werr)
			continue
		}
		if worktree == "" {
			continue
		}
		if _, statErr := os.Stat(worktree); statErr != nil {
			continue
		}
		block, safetyErr := d.automationRunCleanupSafety(run)
		if safetyErr != nil {
			d.logf("automation cleanup %d: run %s: %v", id, run.ID, safetyErr)
			continue
		}
		switch block {
		case automationRunCleanupLiveSession:
			d.logf("automation cleanup %d: run %s: kept active (live session)", id, run.ID)
			keptActive = append(keptActive, run.ID)
			continue
		case automationRunCleanupBoundThread:
			d.logf("automation cleanup %d: run %s: kept active (bound continuity thread)", id, run.ID)
			keptActive = append(keptActive, run.ID)
			continue
		case automationRunCleanupDirtyWorktree:
			keptDirty = append(keptDirty, run.ID)
			continue
		}
		if removeErr := d.removeAutomationRunWorktree(run); removeErr != nil {
			d.logf("automation cleanup %d: run %s: %v", id, run.ID, removeErr)
			continue
		}
		cleaned = append(cleaned, run.ID)
	}
	if len(cleaned) > 0 || len(keptDirty) > 0 || len(keptActive) > 0 {
		d.logf("automation cleanup %d: cleaned %d worktree(s), kept %d dirty, %d active", id, len(cleaned), len(keptDirty), len(keptActive))
	}
	return cleaned, keptDirty, keptActive, nil
}
