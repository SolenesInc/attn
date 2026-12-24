package daemon

import (
	"cmp"
	"time"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) handleAutomationStatesGet(client *wsClient, msg *protocol.AutomationStatesGetMessage) {
	profile := client.selectedProfile()
	definitions, err := d.automationsAsked(profile, msg.DefinitionIds)
	if err != nil {
		d.logf("automations: read their states: %v", err)
		return
	}
	answer := protocol.AutomationStatesMessage{Event: protocol.EventAutomationStates, ProfileID: profile, DefinitionIds: msg.DefinitionIds, Automations: make([]protocol.AutomationState, 0, len(definitions))}
	for _, definition := range definitions {
		state, err := d.automationStateWire(definition)
		if err != nil {
			d.logf("automations: read the state of %d: %v", definition.ID, err)
			return
		}
		answer.Automations = append(answer.Automations, state)
	}
	d.sendToClient(client, answer)
}

func (d *Daemon) automationsAsked(profile string, ids []int) ([]store.AutomationDefinition, error) {
	automations := d.profileStore(profile)
	if len(ids) == 0 {
		return automations.ListAutomationDefinitionsIncludingDeleted()
	}
	var definitions []store.AutomationDefinition
	for _, id := range ids {
		definition, err := automations.GetAutomationDefinitionIncludingDeleted(id)
		if err != nil {
			return nil, err
		}
		if definition != nil {
			definitions = append(definitions, *definition)
		}
	}
	return definitions, nil
}

func (d *Daemon) automationStateWire(definition store.AutomationDefinition) (protocol.AutomationState, error) {
	spec := routineSpec(definition)
	state := protocol.AutomationState{
		ID:       definition.ID,
		Name:     definition.Name,
		Enabled:  definition.Enabled,
		Removed:  definition.DeletedAt != nil,
		Bot:      optional(spec.Bot),
		When:     triggerWords(spec),
		Prompt:   spec.Prompt,
		Revision: definition.Revision,
	}
	if schedule := spec.Trigger.Schedule; schedule != nil {
		state.Cron, state.At, state.TimeZone = optional(schedule.Cron), optional(schedule.At), optional(schedule.TimeZone)
		if next, due := d.automationNextRun(definition, *schedule, d.clock.Now()); due && !state.Removed {
			state.NextRunAt = protocol.Ptr(next.Format(time.RFC3339))
		}
	}
	if spec.Bot != "" {
		chat, _, err := d.store.RoutineChatOf(definition.ID)
		if err != nil {
			return state, err
		}
		state.Session = d.openSession(definition.ProfileID, chat.Session)
	}
	runs, err := d.store.ListRoutineRuns(definition.ID, routineRunsShown)
	if err != nil {
		return state, err
	}
	state.Runs = make([]protocol.AutomationStateRun, 0, len(runs))
	for _, run := range runs {
		state.Runs = append(state.Runs, protocol.AutomationStateRun{
			ID:      run.ID,
			At:      d.routineRunDue(run).In(runLocation(spec)).Format(time.RFC3339),
			State:   run.State,
			Outcome: optional(run.Outcome),
			Line:    optional(cmp.Or(run.Line, bot.FirstLine(run.LastError).Text)),
			Session: d.openSession(definition.ProfileID, run.SessionID),
		})
	}
	return state, nil
}

func (d *Daemon) openSession(profile string, id protocol.SessionID) *protocol.SessionID {
	if id == "" || d.profileStore(profile).GetSession(id) == nil {
		return nil
	}
	return &id
}

func triggerWords(spec automation.DefinitionSpec) string {
	switch {
	case spec.Bot != "":
		return spec.Trigger.RoutineWords()
	case spec.Trigger.Schedule != nil:
		return spec.Trigger.Schedule.Words()
	case spec.Trigger.Type == "github_review_requested":
		return "When GitHub asks for a review"
	}
	return "When started"
}

func (d *Daemon) handleAutomationVersionsGet(client *wsClient, msg *protocol.AutomationVersionsGetMessage) {
	definition, err := d.profileStore(client.selectedProfile()).GetAutomationDefinitionIncludingDeleted(msg.DefinitionID)
	if err != nil {
		d.logf("automations: read %d: %v", msg.DefinitionID, err)
		return
	}
	answer := protocol.AutomationVersionsMessage{Event: protocol.EventAutomationVersions, DefinitionID: msg.DefinitionID, Versions: []protocol.AutomationVersion{}}
	if definition != nil {
		if answer.Versions, err = d.automationVersionsWire(definition.ID); err != nil {
			d.logf("automations: read the versions of %d: %v", definition.ID, err)
			return
		}
	}
	d.sendToClient(client, answer)
}

func (d *Daemon) automationVersionsWire(definitionID int) ([]protocol.AutomationVersion, error) {
	versions, err := d.store.ListAutomationVersions(definitionID)
	if err != nil {
		return nil, err
	}
	out := make([]protocol.AutomationVersion, 0, len(versions))
	for _, version := range versions {
		spec := routineSpec(store.AutomationDefinition{SpecJSON: version.SpecJSON})
		out = append(out, protocol.AutomationVersion{
			Revision: version.Revision, Name: spec.Name, When: triggerWords(spec), Prompt: spec.Prompt,
			Removed: version.Removed, SavedAt: version.SavedAt.Format(time.RFC3339),
		})
	}
	return out, nil
}
