package store

import (
	"fmt"
	"testing"
	"time"
)

func TestAnAutomationKeepsItsTenNewestVersions(t *testing.T) {
	s, _ := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	ps := s.ForProfile(home.ID)
	now := time.Now().UTC()
	spec := func(change int) string { return fmt.Sprintf(`{"name":"Check","prompt":"Change %d."}`, change) }
	made, err := ps.UpsertAutomationDefinition(0, "Check", spec(0), now)
	if err != nil {
		t.Fatal(err)
	}
	for change := 1; change <= 12; change++ {
		if _, err := ps.UpsertAutomationDefinition(made.ID, "Check", spec(change), now); err != nil {
			t.Fatal(err)
		}
	}
	versions, err := s.ListAutomationVersions(made.ID)
	if err != nil {
		t.Fatal(err)
	}
	if len(versions) != 10 || versions[0].Revision != 13 || versions[9].Revision != 4 {
		t.Fatalf("after 12 changes it keeps %+v, want the 10 newest, revisions 13 to 4", versions)
	}
	t.Logf("12 changes: %d versions kept, revisions %d to %d", len(versions), versions[0].Revision, versions[9].Revision)
}
