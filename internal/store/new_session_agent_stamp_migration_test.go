package store

import (
	"path/filepath"
	"testing"
)

func TestANewDatabaseNamesNoHarnessForNewSessionsOrTheAdvisor(t *testing.T) {
	s, err := NewWithDB(filepath.Join(t.TempDir(), "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if agent := s.GetSetting("new_session_agent"); agent != "" {
		t.Errorf("a new database's new_session_agent is %q, want it unset until the user picks a harness", agent)
	}
	if advisor := s.GetSetting("garden.advisor"); advisor != "" {
		t.Errorf("a new database's advisor is %q, want it unset until the user picks a harness", advisor)
	}
}
