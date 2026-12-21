package store

import (
	"encoding/json"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/automation"
)

func TestJoinQueueMigrationPutsEveryAutomationThatStartsAgentsInTheQueue(t *testing.T) {
	const beforeJoinQueue = 1796389275955653 - 1
	path := filepath.Join(t.TempDir(), "join-queue.db")
	old, err := newStoreAtVersion(path, beforeJoinQueue)
	if err != nil {
		t.Fatal(err)
	}
	profile, _ := mustCreateProfile(t, old, "Work")
	before := func(spec automation.DefinitionSpec) string {
		spec.APIVersion = automation.APIVersion
		encoded, err := json.Marshal(spec)
		if err != nil {
			t.Fatal(err)
		}
		return string(encoded)
	}
	nightly := before(automation.DefinitionSpec{ID: 1, Name: "Nightly <check>", Trigger: automation.TriggerSpec{Type: "manual"}, Prompt: "Check.",
		Launch: automation.LaunchSpec{Driver: "claude"}, Location: automation.LocationSpec{Type: "directory", Path: "/work/shop"}})
	retired := before(automation.DefinitionSpec{ID: 2, Name: "Retired", Trigger: automation.TriggerSpec{Type: "manual"}, Prompt: "Old.",
		Launch: automation.LaunchSpec{Driver: "codex"}, Location: automation.LocationSpec{Type: "directory", Path: "/work/old"}})
	letter := before(automation.DefinitionSpec{ID: 3, Name: "Letter", Trigger: automation.TriggerSpec{Type: "manual"}, Member: "scout", Prompt: "Write."})
	if _, err := old.home.db.Exec(`INSERT INTO automation_definitions(id,name,enabled,revision,spec_json,created_at,updated_at,deleted_at,profile_id) VALUES
		(1,'Nightly <check>',1,4,?,'2026-11-01T00:00:00Z','2026-11-01T00:00:00Z','',?),
		(2,'Retired',1,1,?,'2026-11-01T00:00:00Z','2026-11-01T00:00:00Z','2026-11-02T00:00:00Z',?),
		(3,'Letter',1,1,?,'2026-11-01T00:00:00Z','2026-11-01T00:00:00Z','',?)`,
		nightly, profile.ID, retired, profile.ID, letter, profile.ID); err != nil {
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	upgraded, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer upgraded.Close()
	for _, id := range []int{1, 2} {
		definition, err := upgraded.GetAutomationDefinitionIncludingDeleted(id)
		if err != nil || definition == nil {
			t.Fatalf("definition %d after the upgrade: %+v (%v)", id, definition, err)
		}
		var spec automation.DefinitionSpec
		if err := json.Unmarshal([]byte(definition.SpecJSON), &spec); err != nil {
			t.Fatal(err)
		}
		if spec.JoinQueue == nil || !*spec.JoinQueue {
			t.Errorf("definition %d reads join_queue %v after the upgrade, want true: %s", id, spec.JoinQueue, definition.SpecJSON)
		}
		if canonical, _ := json.Marshal(spec); string(canonical) != definition.SpecJSON || definition.Revision != map[int]int{1: 4, 2: 1}[id] {
			t.Errorf("definition %d stored %s at revision %d, want the canonical %s at its old revision, so reapplying it changes nothing", id, definition.SpecJSON, definition.Revision, canonical)
		}
	}
	if definition, err := upgraded.GetAutomationDefinition(3); err != nil || definition == nil || definition.SpecJSON != letter {
		t.Errorf("the member automation stored %+v (%v) after the upgrade, want its spec untouched: it starts no agent", definition, err)
	}
}
