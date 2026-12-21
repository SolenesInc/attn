package daemon

import (
	"strconv"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) broadcastAutomationsChanged(definitionIDs ...int) {
	if d == nil {
		return
	}
	facts := make([]bus.Event, 0, len(definitionIDs))
	for _, id := range definitionIDs {
		if id == 0 {
			continue
		}
		facts = append(facts, bus.Event{Name: FactAutomationChanged, Subject: strconv.Itoa(id)})
	}
	d.publishFacts(facts)
}

func (d *Daemon) projectAutomationsChanged(definitionIDs ...int) {
	if d == nil || d.wsHub == nil || len(definitionIDs) == 0 {
		return
	}
	byProfile := map[string][]int{}
	for _, id := range definitionIDs {
		if id == 0 {
			continue
		}
		def, err := d.store.GetAutomationDefinitionIncludingDeleted(id)
		if err != nil || def == nil || def.ProfileID == "" {
			continue
		}
		byProfile[def.ProfileID] = append(byProfile[def.ProfileID], id)
	}
	for profileID, ids := range byProfile {
		d.wsHub.PublishToProfile(profileID, &protocol.AutomationsChangedMessage{
			Event:         protocol.EventAutomationsChanged,
			DefinitionIds: ids,
		})
	}
}
