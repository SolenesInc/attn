package daemon

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func automationProvenance(record store.AutomationProvenanceRecord) (*protocol.AutomationProvenance, automation.DefinitionSpec, error) {
	provenance := &protocol.AutomationProvenance{
		RunID:          record.RunID,
		DefinitionID:   record.DefinitionID,
		DefinitionName: record.DefinitionName,
		TriggerType:    "unknown",
	}
	var spec automation.DefinitionSpec
	if err := json.Unmarshal([]byte(record.DefinitionSpecJSON), &spec); err != nil {
		return provenance, automation.DefinitionSpec{}, fmt.Errorf("parse automation definition %d provenance: %w", record.DefinitionID, err)
	}
	provenance.TriggerType = spec.Trigger.Type
	if record.Provider == "schedule" && spec.Trigger.Continuity == "singleton" && !spec.Trigger.Schedule.OneTime() && record.SingletonSessionID != record.SessionID {
		provenance.Superseded = protocol.Ptr(true)
	}
	if record.Provider != "github" {
		return provenance, spec, nil
	}
	input, err := automation.ParsePullRequestInput(json.RawMessage(record.PayloadJSON))
	if err != nil {
		return provenance, spec, fmt.Errorf("parse automation run %s pull request provenance: %w", record.RunID, err)
	}
	pr := &protocol.PullRequestProvenance{
		Repository: input.RepositoryIdentity(),
		Number:     input.Number,
		URL:        input.URL,
		HeadSHA:    input.HeadSHA,
	}
	if title := strings.TrimSpace(input.Title); title != "" {
		pr.Title = protocol.Ptr(title)
	}
	provenance.PullRequest = pr
	return provenance, spec, nil
}

func (d *Daemon) latestAutomationProvenance() (bySession map[protocol.SessionID]*protocol.AutomationProvenance, inAutomationsQueue map[protocol.SessionID]bool) {
	bySession = make(map[protocol.SessionID]*protocol.AutomationProvenance)
	inAutomationsQueue = make(map[protocol.SessionID]bool)
	records, err := d.store.ListLatestAutomationProvenanceRecords()
	if err != nil {
		d.logf("list automation provenance: %v", err)
		return bySession, inAutomationsQueue
	}
	for _, record := range records {
		if record.SessionID == "" || bySession[record.SessionID] != nil {
			continue
		}
		provenance, spec, err := automationProvenance(record)
		if err != nil {
			d.logf("automation provenance: %v", err)
		}
		bySession[record.SessionID] = provenance
		if spec.RunsInAutomationsQueue() {
			inAutomationsQueue[record.SessionID] = true
		}
	}
	return bySession, inAutomationsQueue
}

func (d *Daemon) automationProvenanceForSession(sessionID protocol.SessionID) (provenance *protocol.AutomationProvenance, inAutomationsQueue bool) {
	record, err := d.store.GetLatestAutomationProvenanceRecordForSession(sessionID)
	if err != nil {
		d.logf("load automation provenance for session %s: %v", sessionID, err)
		return nil, false
	}
	if record == nil {
		return nil, false
	}
	provenance, spec, err := automationProvenance(*record)
	if err != nil {
		d.logf("automation provenance for session %s: %v", sessionID, err)
	}
	return provenance, spec.RunsInAutomationsQueue()
}

func automationsQueueField(inAutomationsQueue bool) *bool {
	if !inAutomationsQueue {
		return nil
	}
	return protocol.Ptr(true)
}

func automationReviewNames(req automation.WorkRequest) (pullRequest, session, seedTitle string, ok bool) {
	input, err := automation.ParsePullRequestInput(req.Context)
	if err != nil {
		return "", "", "", false
	}
	pullRequest = fmt.Sprintf("%s#%d", input.Repository, input.Number)
	session = pullRequest
	if model := strings.TrimSpace(req.Launch.Model); model != "" {
		session += " · " + model
	}
	return pullRequest, session, "Review " + session, true
}
