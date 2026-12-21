package daemon

import (
	"context"
	"encoding/json"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) recoverAutomations(homeCtx context.Context) {
	if homeCtx == nil || homeCtx.Err() != nil {
		return
	}
	runs, err := d.store.ListPendingAutomationRuns()
	if err != nil {
		d.logf("automation recovery list: %v", err)
		return
	}
	for i := range runs {
		if homeCtx.Err() != nil {
			return
		}
		occurrence, occurrenceErr := d.store.GetAutomationOccurrence(runs[i].OccurrenceID)
		if occurrenceErr != nil {
			d.logf("automation recovery occurrence %s: %v", runs[i].OccurrenceID, occurrenceErr)
			continue
		}
		d.home.automationMu.Lock()
		run, err := d.store.GetAutomationRun(runs[i].ID)
		if err == nil && run.State == store.AutomationRunStatePending && automationRunRecovers(run, occurrence) {
			err = d.deliverAutomationRun(homeCtx, run)
			if err != nil && homeCtx.Err() == nil {
				_, err = d.handleAutomationDeliveryError(run, err)
			}
		}
		d.home.automationMu.Unlock()
		if err != nil {
			d.logf("automation recovery run %s: %v", runs[i].ID, err)
		}
	}
}

func automationRunRecovers(run *store.AutomationRun, occurrence *store.AutomationOccurrence) bool {
	return run.LaunchedAt != nil || occurrence == nil || occurrence.Provider != "github"
}

func (d *Daemon) recoverAutomationsAtStart(homeCtx context.Context) bool {
	if homeCtx == nil || homeCtx.Err() != nil {
		return true
	}
	if d.pendingRunNeedsGitHub() {
		pausepoint.At(pausepoint.AutomationRecoveryAwaitsGitHub)
		select {
		case <-d.home.gitHubHostsKnown:
		case <-homeCtx.Done():
			return d.home.Held() || d.home.Yielded() || !d.enrollmentStatus().IsHome()
		}
	}
	if d.stopping() {
		return false
	}
	if homeCtx.Err() != nil {
		return true
	}
	d.recoverAutomations(homeCtx)
	return true
}

func (d *Daemon) pendingRunNeedsGitHub() bool {
	runs, err := d.store.ListPendingAutomationRuns()
	if err != nil {
		d.logf("automation recovery list: %v", err)
		return false
	}
	for i := range runs {
		occurrence, err := d.store.GetAutomationOccurrence(runs[i].OccurrenceID)
		if err != nil {
			d.logf("automation recovery occurrence %s: %v", runs[i].OccurrenceID, err)
			continue
		}
		var snapshot automation.Snapshot
		if err := json.Unmarshal([]byte(runs[i].SnapshotJSON), &snapshot); err != nil {
			continue
		}
		if automationRunRecovers(&runs[i], occurrence) && snapshot.Location.Type == "repository_worktree" {
			return true
		}
	}
	return false
}
