package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"time"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/bus"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type automationRefusal struct {
	Code string
	Err  error
}

func (r *automationRefusal) Error() string { return r.Err.Error() }
func (r *automationRefusal) Unwrap() error { return r.Err }

const (
	automationErrCodeRevisionConflict = "revision_conflict"
	automationErrCodeDeletedElsewhere = "deleted_elsewhere"
	automationErrCodeIDMismatch       = "id_mismatch"
	automationErrCodeValidation       = "validation"
	automationErrCodeNothingToRevert  = "nothing_to_revert"
)

const wsAutomationMutationTimeout = 25 * time.Second

func (d *Daemon) validateAutomationSpec(raw, scope string) (automation.DefinitionSpec, []byte, error) {
	lookup := func(id int) (automation.DefinitionSpec, bool) {
		return d.savedDefinition(scope, id)
	}
	spec, canonical, err := automation.ParseDefinitionEdit([]byte(raw), lookup)
	if err != nil {
		return spec, nil, err
	}
	if !spec.StartsAgent() {
		return spec, canonical, nil
	}
	if _, err := d.resolveDelegationAgent(spec.Launch.Driver, harness.Terminal); err != nil {
		return spec, nil, err
	}
	if err := d.validateHarnessModelEffort(spec.Launch.Driver, harness.Terminal, spec.Launch.Model, spec.Launch.Effort); err != nil {
		return spec, nil, err
	}
	if err := d.harnessOf(spec.Launch.Driver).Accept(d.factsOrNone(spec.Launch.Driver, harness.Terminal), harness.Request{AutoApprove: true, AutomationExecutable: spec.Launch.Executable != "", Advisor: spec.Launch.Advisor != ""}); err != nil {
		return spec, nil, err
	}
	saved, _ := d.savedDefinition(scope, spec.ID)
	for identity, source := range spec.Location.RepositorySources.Overrides {
		if saved.Location.RepositorySources.Overrides[identity].Path == source.Path {
			continue
		}
		if _, err := gitValue(context.Background(), d.gitExecution(), gitTask{Kind: gitTaskAutomation, Lane: gitInteractive}, func(ctx context.Context, client *attngit.Client) (string, error) {
			return client.ValidateLocalClone(ctx, source.Path, identity)
		}); err != nil {
			return spec, nil, fmt.Errorf("repository override %s: %w", identity, err)
		}
	}
	return spec, canonical, nil
}

func (d *Daemon) savedDefinition(scope string, id int) (automation.DefinitionSpec, bool) {
	var saved automation.DefinitionSpec
	if id == 0 {
		return saved, false
	}
	definition, err := d.profileStore(scope).GetAutomationDefinition(id)
	if err != nil || definition == nil || json.Unmarshal([]byte(definition.SpecJSON), &saved) != nil {
		return saved, false
	}
	return saved, true
}

func (d *Daemon) automationApplyWithGuards(ctx context.Context, raw, profileID, scope string, expectedID *int, expectedRevision *int, launch *launchDesktopWrite, by protocol.SessionID) (*store.AutomationDefinition, error) {
	spec, canonical, err := d.validateAutomationSpec(raw, scope)
	if err != nil {
		return nil, &automationRefusal{Code: automationErrCodeValidation, Err: err}
	}
	if expectedID != nil && *expectedID != 0 && spec.ID != *expectedID {
		return nil, &automationRefusal{Code: automationErrCodeIDMismatch, Err: fmt.Errorf("definition id %d in the YAML does not match the definition being edited (%d) — apply is keyed on the id inside the YAML, so creation must omit the id", spec.ID, *expectedID)}
	}
	guard := func(existing *store.AutomationDefinition) error {
		if scope != "" && existing != nil && existing.ProfileID != scope {
			return fmt.Errorf("automation %d does not exist or was deleted; create a new automation without an id", spec.ID)
		}
		if expectedRevision == nil {
			return nil
		}
		if *expectedRevision == 0 {
			if spec.ID != 0 {
				return &automationRefusal{Code: automationErrCodeValidation, Err: errors.New("create an automation without an id; numeric ids are assigned automatically")}
			}
			return nil
		}
		if existing == nil || existing.DeletedAt != nil {
			return &automationRefusal{Code: automationErrCodeDeletedElsewhere, Err: fmt.Errorf("automation %d was deleted elsewhere while you were editing it — your changes were not saved; close this editor and create a new automation", spec.ID)}
		}
		if existing.Revision != *expectedRevision {
			return &automationRefusal{Code: automationErrCodeRevisionConflict, Err: errors.New("automation definition changed elsewhere — reload before saving")}
		}
		return nil
	}
	if spec.ID == 0 || profileID == "" {
		profile, err := d.requestedOrRecentProfile(profileID)
		if err != nil {
			return nil, &automationRefusal{Code: automationErrCodeValidation, Err: err}
		}
		profileID = profile.ID
	}
	return d.saveAutomation(ctx, spec, canonical, profileID, guard, launch, false, automationChange{by: by})
}

type automationChange struct {
	by       protocol.SessionID
	reverted bool
}

func (d *Daemon) automationRevert(ctx context.Context, scope string, definitionID int, by protocol.SessionID) (*store.AutomationDefinition, error) {
	definition, err := d.profileStore(scope).GetAutomationDefinitionIncludingDeleted(definitionID)
	if err != nil {
		return nil, err
	}
	if definition == nil {
		return nil, fmt.Errorf("automation %d not found", definitionID)
	}
	versions, err := d.store.ListAutomationVersions(definitionID)
	if err != nil {
		return nil, err
	}
	if len(versions) == 0 {
		return nil, &automationRefusal{Code: automationErrCodeNothingToRevert, Err: fmt.Errorf("automation %d has no kept version to go back to", definitionID)}
	}
	unmoved := func(existing *store.AutomationDefinition) error {
		if existing == nil || existing.Revision != definition.Revision {
			return &automationRefusal{Code: automationErrCodeRevisionConflict, Err: fmt.Errorf("automation %d changed elsewhere while it was being reverted", definitionID)}
		}
		return nil
	}
	if len(versions) == 1 || versions[1].Removed {
		if err := d.automationRemove(ctx, scope, definitionID, unmoved, automationChange{by: by, reverted: true}); err != nil {
			return nil, err
		}
		return d.profileStore(scope).GetAutomationDefinitionIncludingDeleted(definitionID)
	}
	spec, canonical, err := d.validateAutomationSpec(versions[1].SpecJSON, scope)
	if err != nil {
		return nil, &automationRefusal{Code: automationErrCodeValidation, Err: err}
	}
	return d.saveAutomation(ctx, spec, canonical, definition.ProfileID, unmoved, nil, definition.DeletedAt != nil, automationChange{by: by, reverted: true})
}

func (d *Daemon) saveAutomation(ctx context.Context, spec automation.DefinitionSpec, canonical []byte, profileID string, guard func(*store.AutomationDefinition) error, launch *launchDesktopWrite, restore bool, change automationChange) (*store.AutomationDefinition, error) {
	existing, saved, err := d.applyAutomation(ctx, spec, canonical, profileID, guard, launch, restore)
	if err == nil {
		d.placeRoutineChange(existing, *saved, change)
	}
	return saved, err
}

func (d *Daemon) applyAutomation(ctx context.Context, spec automation.DefinitionSpec, canonical []byte, profileID string, guard func(*store.AutomationDefinition) error, launch *launchDesktopWrite, restore bool) (existing, saved *store.AutomationDefinition, err error) {
	d.home.automationMu.Lock()
	defer d.home.automationMu.Unlock()
	if err := ctx.Err(); err != nil {
		return nil, nil, fmt.Errorf("deadline exceeded waiting for an in-flight automation delivery: %w", err)
	}
	existing, err = d.profileStore(profileID).GetAutomationDefinitionIncludingDeleted(spec.ID)
	if err != nil {
		return nil, nil, err
	}
	if guard != nil {
		if err := guard(existing); err != nil {
			return existing, nil, err
		}
	}
	saved, err = d.applyAutomationLocked(spec, canonical, profileID, existing, launch, restore)
	return existing, saved, err
}

func (d *Daemon) applyAutomationLocked(spec automation.DefinitionSpec, canonical []byte, profileID string, existing *store.AutomationDefinition, launch *launchDesktopWrite, restore bool) (*store.AutomationDefinition, error) {
	var err error
	now := d.clock.Now()
	if err := spec.Trigger.Schedule.OnHomeClock(homeTimeZone()).RefusePassedOneTime(now); err != nil {
		return nil, &automationRefusal{Code: automationErrCodeValidation, Err: err}
	}
	owner := profileID
	if existing != nil {
		owner = existing.ProfileID
	}
	if spec.Member != "" {
		if launch != nil && (launch.ref != nil || launch.setting != nil) {
			return nil, &automationRefusal{Code: automationErrCodeValidation, Err: errors.New("an automation that messages a member opens no desktop; leave out the launch desktop")}
		}
		if spec, canonical, err = d.addressAutomationMember(spec, owner); err != nil {
			return nil, &automationRefusal{Code: automationErrCodeValidation, Err: err}
		}
	}
	if spec, canonical, err = d.addressRoutine(spec, canonical, existing, owner, launch); err != nil {
		return nil, &automationRefusal{Code: automationErrCodeValidation, Err: err}
	}
	var setting *store.LaunchDesktopSetting
	if launch != nil {
		setting = storeLaunchSetting(launch.setting)
	}
	if launch != nil && launch.ref != nil {
		chosen, err := d.launchDesktopFromRef(owner, spec.Name, *launch.ref, launch.name)
		if err != nil {
			return nil, err
		}
		setting = &chosen
	}
	definition, err := d.profileStore(owner).UpsertAutomationDefinitionWithLaunch(spec.ID, spec.Name, string(canonical), now, setting, restore, FactAutomationChanged)
	if profiles.CodeOf(err) == profiles.CodeCrossProfile {
		return nil, fmt.Errorf("automation %d does not exist or was deleted; create a new automation without an id", spec.ID)
	}
	if err != nil {
		return definition, err
	}
	if err := d.rotateContinuityBindingsIfContractChanged(existing, spec, definition); err != nil {
		return definition, err
	}
	if setting != nil || existing == nil || restore {
		d.publishArrangementChanged(definition.ProfileID)
	}
	d.announceCommitted()
	d.renameRoutineChat(*definition)
	if err := d.redecorateSessionsOfDefinition(existing, spec, definition); err != nil {
		return definition, err
	}
	if definition.Enabled {
		return definition, nil
	}
	return definition, d.cancelPendingAutomationRuns(definition.ID, store.AutomationCancelReasonDefinitionDisabled)
}

func (d *Daemon) redecorateSessionsOfDefinition(existing *store.AutomationDefinition, spec automation.DefinitionSpec, updated *store.AutomationDefinition) error {
	if existing != nil {
		var before automation.DefinitionSpec
		if json.Unmarshal([]byte(existing.SpecJSON), &before) != nil || before.RunsInAutomationsQueue() != spec.RunsInAutomationsQueue() {
			var facts []bus.Event
			for _, session := range d.profileStore(updated.ProfileID).ListSessions("") {
				facts = append(facts, d.sessionStateChangedEvent(session.ID))
			}
			d.publishFacts(facts)
			return nil
		}
	}
	records, err := d.store.ListLatestAutomationProvenanceRecords()
	if err != nil {
		return err
	}
	var facts []bus.Event
	for _, record := range records {
		if record.DefinitionID == updated.ID {
			facts = append(facts, d.sessionStateChangedEvent(record.SessionID))
		}
	}
	d.publishFacts(facts)
	return nil
}

func (d *Daemon) rotateContinuityBindingsIfContractChanged(existing *store.AutomationDefinition, spec automation.DefinitionSpec, updated *store.AutomationDefinition) error {
	if existing == nil {
		return nil
	}
	rotate := false
	if existing.Revision != updated.Revision {
		var oldSpec automation.DefinitionSpec
		if err := json.Unmarshal([]byte(existing.SpecJSON), &oldSpec); err != nil {
			rotate = true
		} else if old, oldErr := automation.Effective(oldSpec, existing.Revision); oldErr != nil {
			rotate = true
		} else if newSnapshot, newErr := automation.Effective(spec, updated.Revision); newErr != nil {
			rotate = true
		} else {
			rotate = !old.ContinuationContract().Equal(newSnapshot.ContinuationContract())
		}
	}
	if !rotate {
		return nil
	}
	return d.store.ReleaseAutomationContinuityBindings(spec.ID, store.AutomationBindingReleasedContractRotated, d.clock.Now())
}

func (d *Daemon) cancelPendingAutomationRuns(definitionID int, reason string) error {
	pending, err := d.store.ListPendingAutomationRuns()
	if err != nil {
		return err
	}
	message := "automation definition disabled before delivery"
	if reason == store.AutomationCancelReasonDefinitionDeleted {
		message = "automation definition deleted before delivery"
	}
	for i := range pending {
		run := pending[i]
		if run.DefinitionID != definitionID {
			continue
		}
		if _, cancelErr := d.cancelAutomationRun(&run, reason, message); cancelErr != nil {
			err = errors.Join(err, cancelErr)
		}
	}
	return err
}

func (d *Daemon) automationSetEnabled(ctx context.Context, scope string, definitionID int, enabled bool) (*store.AutomationDefinition, error) {
	d.home.automationMu.Lock()
	defer d.home.automationMu.Unlock()
	if err := ctx.Err(); err != nil {
		return nil, fmt.Errorf("deadline exceeded waiting for an in-flight automation delivery: %w", err)
	}
	fact := busFact(FactAutomationChanged, strconv.Itoa(definitionID))
	definition, changed, err := d.profileStore(scope).SetAutomationEnabled(definitionID, enabled, d.clock.Now(), fact)
	if profiles.CodeOf(err) == profiles.CodeCrossProfile {
		return nil, fmt.Errorf("automation %d not found", definitionID)
	}
	if err != nil {
		return nil, err
	}
	if definition == nil {
		return nil, fmt.Errorf("automation %d not found", definitionID)
	}
	if !changed {
		return definition, nil
	}
	if !enabled {
		err = d.cancelPendingAutomationRuns(definitionID, store.AutomationCancelReasonDefinitionDisabled)
	}
	d.announceCommitted()
	return definition, err
}

func (d *Daemon) automationDelete(ctx context.Context, scope string, definitionID int, by protocol.SessionID) error {
	return d.automationRemove(ctx, scope, definitionID, nil, automationChange{by: by})
}

func (d *Daemon) automationRemove(ctx context.Context, scope string, definitionID int, guard func(*store.AutomationDefinition) error, change automationChange) error {
	existing, err := d.removeAutomation(ctx, scope, definitionID, guard)
	if err != nil {
		return err
	}
	removed, err := d.profileStore(scope).GetAutomationDefinitionIncludingDeleted(definitionID)
	if err != nil || removed == nil {
		return err
	}
	d.placeRoutineChange(existing, *removed, change)
	return nil
}

func (d *Daemon) removeAutomation(ctx context.Context, scope string, definitionID int, guard func(*store.AutomationDefinition) error) (*store.AutomationDefinition, error) {
	d.home.automationMu.Lock()
	defer d.home.automationMu.Unlock()
	if err := ctx.Err(); err != nil {
		return nil, fmt.Errorf("deadline exceeded waiting for an in-flight automation delivery: %w", err)
	}
	definition, err := d.profileStore(scope).GetAutomationDefinition(definitionID)
	if err != nil {
		return nil, err
	}
	if definition == nil {
		return nil, fmt.Errorf("automation %d not found", definitionID)
	}
	if guard != nil {
		if err := guard(definition); err != nil {
			return nil, err
		}
	}
	return definition, d.removeAutomationLocked(definitionID, d.clock.Now())
}

func (d *Daemon) removeAutomationLocked(definitionID int, now time.Time) error {
	if err := d.cancelPendingAutomationRuns(definitionID, store.AutomationCancelReasonDefinitionDeleted); err != nil {
		return err
	}
	if err := d.store.DeactivateAutomationReviewRequestEdges(definitionID, now); err != nil {
		return err
	}
	if err := d.store.ReleaseAutomationContinuityBindings(definitionID, store.AutomationBindingReleasedDefinitionDeleted, now); err != nil {
		return err
	}
	if err := d.store.FenceAutomationProviderCursors(definitionID, now); err != nil {
		return err
	}
	fact := busFact(FactAutomationChanged, strconv.Itoa(definitionID))
	if err := d.store.DeleteAutomationDefinition(definitionID, now, fact); err != nil {
		return err
	}
	d.announceCommitted()
	return nil
}
