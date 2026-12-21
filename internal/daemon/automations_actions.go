package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func automationDefinitionYAML(def store.AutomationDefinition) (string, error) {
	var spec automation.DefinitionSpec
	if err := json.Unmarshal([]byte(def.SpecJSON), &spec); err != nil {
		return "", fmt.Errorf("parse stored definition %d: %w", def.ID, err)
	}
	rendered, err := automation.MarshalDefinitionYAML(spec)
	if err != nil {
		return "", fmt.Errorf("render definition %d: %w", def.ID, err)
	}
	return string(rendered), nil
}

const automationRunSummaryListCap = 100

func (d *Daemon) actionAutomationDefinitionsGet(msg *protocol.AutomationDefinitionsGetMessage, scope string) protocol.AutomationDefinitionsResultMessage {
	result := protocol.AutomationDefinitionsResultMessage{
		Event:     protocol.EventAutomationDefinitionsResult,
		RequestID: msg.RequestID,
	}
	var definitions []store.AutomationDefinition
	var err error
	if scope != "" {
		definitions, err = d.profileStore(scope).ListAutomationDefinitions()
	} else {
		definitions, err = d.store.ListAutomationDefinitions()
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	lastRuns, err := d.store.LatestAutomationRunPerDefinition()
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	result.Success = true
	result.Definitions = make([]protocol.AutomationDefinitionSummary, len(definitions))
	for i := range definitions {
		var lastRun *store.AutomationRunWithOccurrenceKey
		if run, ok := lastRuns[definitions[i].ID]; ok {
			lastRun = &run
		}
		result.Definitions[i] = d.buildAutomationDefinitionSummary(definitions[i], lastRun)
	}
	return result
}

func (d *Daemon) actionAutomationDefinitionGet(msg *protocol.AutomationDefinitionGetMessage, scope string) protocol.AutomationDefinitionResultMessage {
	result := protocol.AutomationDefinitionResultMessage{
		Event:     protocol.EventAutomationDefinitionResult,
		RequestID: msg.RequestID,
	}
	if msg.DefinitionID == 0 {
		template, err := automation.StarterTemplateYAML()
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
			return result
		}
		starterJSON, err := json.Marshal(automation.StarterDefinition)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
			return result
		}
		result.Success = true
		result.SpecYaml = protocol.Ptr(string(template))
		result.SpecJson = protocol.Ptr(string(starterJSON))
		return result
	}
	var definition *store.AutomationDefinition
	var err error
	if scope != "" {
		definition, err = d.profileStore(scope).GetAutomationDefinition(msg.DefinitionID)
	} else {
		definition, err = d.store.GetAutomationDefinition(msg.DefinitionID)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	if definition == nil {
		result.Error = protocol.Ptr("automation definition not found")
		return result
	}
	specYAML, err := automationDefinitionYAML(*definition)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	var runs []store.AutomationRunWithOccurrenceKey
	if scope != "" {
		runs, err = d.profileStore(scope).ListAutomationRunsWithOccurrenceKeys(definition.ID, 1)
	} else {
		runs, err = d.store.ListAutomationRunsWithOccurrenceKeys(definition.ID, 1)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	var lastRun *store.AutomationRunWithOccurrenceKey
	if len(runs) > 0 {
		lastRun = &runs[0]
	}
	result.Success = true
	result.SpecYaml = protocol.Ptr(specYAML)
	result.SpecJson = protocol.Ptr(definition.SpecJSON)
	summary := d.buildAutomationDefinitionSummary(*definition, lastRun)
	result.Definition = &summary
	return result
}

func (d *Daemon) actionAutomationRunsGet(msg *protocol.AutomationRunsGetMessage, scope string) protocol.AutomationRunsResultMessage {
	result := protocol.AutomationRunsResultMessage{
		Event:        protocol.EventAutomationRunsResult,
		RequestID:    msg.RequestID,
		DefinitionID: msg.DefinitionID,
	}
	var runs []store.AutomationRunWithOccurrenceKey
	var err error
	if scope != "" {
		runs, err = d.profileStore(scope).ListAutomationRunsWithOccurrenceKeys(msg.DefinitionID, automationRunSummaryListCap+1)
	} else {
		runs, err = d.store.ListAutomationRunsWithOccurrenceKeys(msg.DefinitionID, automationRunSummaryListCap+1)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	if len(runs) > automationRunSummaryListCap {
		runs = runs[:automationRunSummaryListCap]
		result.Truncated = protocol.Ptr(true)
	}
	result.Success = true
	result.Runs = make([]protocol.AutomationRunSummary, len(runs))
	for i := range runs {
		result.Runs[i] = d.automationRunSummary(runs[i])
	}
	return result
}

func (d *Daemon) actionAutomationValidate(msg *protocol.AutomationValidateMessage, scope string) protocol.AutomationValidateResultMessage {
	result := protocol.AutomationValidateResultMessage{
		Event:     protocol.EventAutomationValidateResult,
		RequestID: msg.RequestID,
	}
	spec, _, err := d.validateAutomationSpec(msg.DefinitionYaml)
	if err == nil && spec.Member != "" {
		profile, profileErr := d.requestedOrRecentProfile(scope)
		err = profileErr
		if err == nil {
			_, _, err = d.addressAutomationMember(spec, profile.ID)
		}
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	result.Success = true
	return result
}

const automationSchedulePreviewRuns = 5

func (d *Daemon) actionAutomationSchedulePreview(msg *protocol.AutomationSchedulePreviewMessage) protocol.AutomationSchedulePreviewResultMessage {
	result := protocol.AutomationSchedulePreviewResultMessage{
		Event:     protocol.EventAutomationSchedulePreviewResult,
		RequestID: msg.RequestID,
	}
	compiled, err := automation.CompileSchedule(automation.ScheduleSpec{Cron: msg.Cron, TimeZone: msg.TimeZone})
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	upcoming := compiled.Upcoming(d.clock.Now(), automationSchedulePreviewRuns)
	result.Success = true
	result.Times = make([]string, len(upcoming))
	for i, at := range upcoming {
		result.Times[i] = at.Format(time.RFC3339)
	}
	return result
}

func (d *Daemon) actionAutomationApply(ctx context.Context, msg *protocol.AutomationApplyMessage, scope string) protocol.AutomationApplyResultMessage {
	result := protocol.AutomationApplyResultMessage{
		Event:     protocol.EventAutomationApplyResult,
		RequestID: msg.RequestID,
	}
	if scope != "" {
		msg.ProfileID = protocol.Ptr(scope)
	}
	definition, err := d.automationApplyWithGuards(ctx, msg.DefinitionYaml, protocol.Deref(msg.ProfileID), scope, msg.ExpectedID, msg.ExpectedRevision, &launchDesktopWrite{ref: msg.LaunchDesktop, name: msg.LaunchDesktopName, setting: msg.LaunchDesktopSetting})
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		var refusal *automationRefusal
		if errors.As(err, &refusal) {
			result.ErrorCode = protocol.Ptr(refusal.Code)
		}
		return result
	}
	result.Success = true
	summary := d.buildAutomationDefinitionSummary(*definition, nil)
	result.Definition = &summary
	specYAML, err := automationDefinitionYAML(*definition)
	if err == nil {
		result.SpecYaml = protocol.Ptr(specYAML)
	}
	return result
}

func (d *Daemon) actionAutomationSetEnabled(ctx context.Context, msg *protocol.AutomationSetEnabledMessage, scope string) protocol.AutomationSetEnabledResultMessage {
	result := protocol.AutomationSetEnabledResultMessage{
		Event:     protocol.EventAutomationSetEnabledResult,
		RequestID: msg.RequestID,
	}
	if d.automationOutOfScope(msg.DefinitionID, scope) {
		result.Error = protocol.Ptr(automationNotFound(msg.DefinitionID))
		return result
	}
	definition, err := d.automationSetEnabled(ctx, msg.DefinitionID, msg.Enabled)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	result.Success = true
	summary := d.buildAutomationDefinitionSummary(*definition, nil)
	result.Definition = &summary
	return result
}

func (d *Daemon) actionAutomationDelete(ctx context.Context, msg *protocol.AutomationDeleteMessage, scope string) protocol.AutomationDeleteResultMessage {
	result := protocol.AutomationDeleteResultMessage{
		Event:     protocol.EventAutomationDeleteResult,
		RequestID: msg.RequestID,
	}
	if d.automationOutOfScope(msg.DefinitionID, scope) {
		result.Error = protocol.Ptr(automationNotFound(msg.DefinitionID))
		return result
	}
	if err := d.automationDelete(ctx, msg.DefinitionID); err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	result.Success = true
	return result
}

func (d *Daemon) actionAutomationCleanup(ctx context.Context, msg *protocol.AutomationCleanupMessage, scope string) protocol.AutomationCleanupResultMessage {
	result := protocol.AutomationCleanupResultMessage{
		Event:     protocol.EventAutomationCleanupResult,
		RequestID: msg.RequestID,
	}
	if d.automationOutOfScope(msg.DefinitionID, scope) {
		result.Error = protocol.Ptr(automationNotFound(msg.DefinitionID))
		return result
	}
	cleaned, keptDirty, keptActive, err := d.automationCleanup(ctx, msg.DefinitionID)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	result.Success = true
	result.Cleaned = cleaned
	result.KeptDirty = keptDirty
	result.KeptActive = keptActive
	return result
}

func (d *Daemon) actionAutomationRun(ctx context.Context, msg *protocol.AutomationRunMessage, scope string) protocol.AutomationRunResultMessage {
	result := protocol.AutomationRunResultMessage{
		Event:     protocol.EventAutomationRunResult,
		RequestID: protocol.Ptr(msg.RequestID),
	}
	prURL := strings.TrimSpace(protocol.Deref(msg.PRURL))
	inputJSON := strings.TrimSpace(protocol.Deref(msg.InputJson))
	if prURL != "" && inputJSON != "" {
		result.Error = protocol.Ptr("pr_url and input_json are mutually exclusive")
		return result
	}
	if d.automationOutOfScope(msg.DefinitionID, scope) {
		result.Error = protocol.Ptr(automationNotFound(msg.DefinitionID))
		return result
	}
	var run *store.AutomationRun
	var err error
	if prURL != "" {
		run, err = d.automationRunPullRequest(ctx, msg.DefinitionID, msg.RequestID, prURL, true)
	} else {
		run, err = d.automationRun(ctx, msg.DefinitionID, msg.RequestID, protocol.Deref(msg.InputJson), true)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		return result
	}
	result.Success = true
	summary := d.automationRunSummary(store.AutomationRunWithOccurrenceKey{AutomationRun: *run})
	result.Run = &summary
	return result
}

func (d *Daemon) buildAutomationDefinitionSummary(def store.AutomationDefinition, lastRun *store.AutomationRunWithOccurrenceKey) protocol.AutomationDefinitionSummary {
	summary := protocol.AutomationDefinitionSummary{
		ProfileID: def.ProfileID,
		ID:        def.ID,
		Name:      def.Name,
		Enabled:   def.Enabled,
		Revision:  def.Revision,
		UpdatedAt: string(protocol.NewTimestamp(def.UpdatedAt)),
	}
	if item, err := d.store.LaunchDesktopItem("automation", strconv.Itoa(def.ID)); err == nil {
		setting := protocolLaunchItem(item).Setting
		summary.LaunchDesktop = &setting
		summary.ProfileName = protocol.Ptr(item.ProfileName)
	} else {
		d.logf("automation launch desktop %d: %v", def.ID, err)
	}
	if lastRun != nil {
		runSummary := d.automationRunSummary(*lastRun)
		summary.LastRun = &runSummary
	}
	var spec automation.DefinitionSpec
	if err := json.Unmarshal([]byte(def.SpecJSON), &spec); err != nil {
		d.logf("automation definition summary parse %d: %v", def.ID, err)
		return summary
	}
	if spec.Trigger.Guard != "" {
		check, err := d.store.GetAutomationGuardCheck(def.ID)
		if err != nil {
			d.logf("automation guard summary %d: %v", def.ID, err)
		} else if check != nil {
			summary.GuardCheck = &protocol.AutomationGuardCheck{
				CheckedAt:      string(protocol.NewTimestamp(check.CheckedAt)),
				Outcome:        check.Outcome,
				ChecksSinceRun: check.ChecksSinceRun,
			}
			if check.Detail != "" {
				summary.GuardCheck.Detail = protocol.Ptr(check.Detail)
			}
		}
	}
	summary.TriggerType = spec.Trigger.Type
	if member := d.automationMemberView(spec.Member); member != nil {
		summary.Member, summary.LaunchDesktop = member, nil
	} else {
		summary.LocationType = protocol.Ptr(spec.Location.Type)
		summary.ApprovalNotice = d.automationApprovalNotice(spec.Launch.Driver)
	}
	if spec.Trigger.Schedule != nil {
		summary.ScheduleCron = protocol.Ptr(spec.Trigger.Schedule.Cron)
		summary.ScheduleTimeZone = protocol.Ptr(spec.Trigger.Schedule.TimeZone)
		if next, due := d.automationNextRun(def, *spec.Trigger.Schedule, d.clock.Now()); due {
			summary.NextRunAt = protocol.Ptr(next.Format(time.RFC3339))
		}
	}
	return summary
}

func (d *Daemon) automationApprovalNotice(driver string) *string {
	if options := d.factsOrNone(driver, harness.Terminal).Options; options.AutoApprove || !options.AutoApproveUnreviewed {
		return nil
	}
	name := d.harnessOf(driver).DisplayName
	return protocol.Ptr(name + " runs this automation with no approval prompts: " + name + " has no reviewer, so what it would ask about is approved without review. Calls its rules deny stay denied.")
}

func (d *Daemon) automationNextRun(def store.AutomationDefinition, schedule automation.ScheduleSpec, now time.Time) (time.Time, bool) {
	if !def.Enabled {
		return time.Time{}, false
	}
	compiled, err := automation.CompileSchedule(schedule)
	if err != nil {
		d.logf("automation next run compile %d: %v", def.ID, err)
		return time.Time{}, false
	}
	cursor, ok, err := d.store.GetAutomationScheduleCursor(def.ID)
	if err != nil {
		d.logf("automation next run cursor %d: %v", def.ID, err)
		return time.Time{}, false
	}
	if !ok {
		cursor = now
	}
	upcoming := compiled.Upcoming(cursor, 1)
	if len(upcoming) == 1 && !upcoming[0].After(now) {
		upcoming = compiled.Upcoming(now, 1)
	}
	if len(upcoming) == 0 {
		return time.Time{}, false
	}
	return upcoming[0], true
}

func (d *Daemon) automationRunSummary(run store.AutomationRunWithOccurrenceKey) protocol.AutomationRunSummary {
	summary := protocol.AutomationRunSummary{
		ID:            run.ID,
		DefinitionID:  run.DefinitionID,
		State:         run.State,
		SeedID:        protocol.Ptr(run.SeedID),
		SessionID:     protocol.Ptr(run.SessionID),
		CreatedAt:     string(protocol.NewTimestamp(run.CreatedAt)),
		UpdatedAt:     string(protocol.NewTimestamp(run.UpdatedAt)),
		OccurrenceKey: protocol.Ptr(run.OccurrenceKey),
	}
	var snapshot automation.Snapshot
	if err := json.Unmarshal([]byte(run.SnapshotJSON), &snapshot); err != nil {
		d.logf("automation run %s snapshot: %v", run.ID, err)
	}
	if member := d.automationMemberView(snapshot.Member); member != nil {
		summary.Member, summary.SeedID, summary.SessionID = member, nil, nil
	}
	if run.LastError != "" {
		summary.LastError = protocol.Ptr(run.LastError)
	}
	if run.Attempts > 0 {
		summary.FailedAttempts = protocol.Ptr(run.Attempts)
	}
	if run.Fix != nil {
		summary.Fix = &protocol.AutomationRunFix{Agent: run.Fix.Agent, Directory: run.Fix.Directory}
	}
	if run.CancelReason != "" {
		summary.CancelReason = protocol.Ptr(run.CancelReason)
	}
	if run.DeliveredAt != nil {
		summary.DeliveredAt = protocol.Ptr(string(protocol.NewTimestamp(*run.DeliveredAt)))
	}
	record := run.Provenance
	if record.RunID == "" {
		loaded, err := d.store.GetAutomationProvenanceRecord(run.ID)
		if err != nil {
			d.logf("automation run %s provenance: %v", run.ID, err)
		} else if loaded != nil {
			record = *loaded
		}
	}
	if record.RunID != "" {
		provenance, _, err := automationProvenance(record)
		if err != nil {
			d.logf("automation run %s provenance: %v", run.ID, err)
		}
		summary.Automation = provenance
	}
	return summary
}

func (d *Daemon) automationOutOfScope(id int, scope string) bool {
	if scope == "" || id == 0 {
		return false
	}
	definition, err := d.store.GetAutomationDefinitionIncludingDeleted(id)
	return err == nil && definition != nil && definition.ProfileID != scope
}

func automationNotFound(id int) string {
	return fmt.Sprintf("automation %d not found", id)
}
