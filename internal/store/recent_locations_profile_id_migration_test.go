package store

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const recentLocationsProfileMigrationVersion = 1797823533331608

func TestRecentLocationsProfileIDMigrationBackfillsFromSessionsAndIsolatesProfiles(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "recent-locations.db")
	old, err := newStoreAtVersion(dbPath, recentLocationsProfileMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	profA, _ := mustCreateProfile(t, old, "Alpha")
	profB, _ := mustCreateProfile(t, old, "Beta")
	selfID := old.MachineID()
	now := time.Now().UTC().Format(time.RFC3339)

	base := t.TempDir()
	dirA := filepath.Join(base, "alpha-repo")
	dirB := filepath.Join(base, "beta-repo")
	dirShared := filepath.Join(base, "shared-repo")
	for _, dir := range []string{dirA, dirB, dirShared} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}

	for _, s := range []struct {
		id, dir, profileID string
	}{
		{"s-a", dirA, profA.ID},
		{"s-b", dirB, profB.ID},
		{"s-shared-a", dirShared, profA.ID},
		{"s-shared-b", dirShared, profB.ID},
	} {
		if _, err := old.home.db.Exec(
			`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host) VALUES (?, ?, ?, 'claude', ?, ?)`,
			s.id, s.id, s.dir, s.profileID, selfID,
		); err != nil {
			t.Fatal(err)
		}
	}

	for _, dir := range []string{dirA, dirB, dirShared} {
		if _, err := old.home.db.Exec(
			`INSERT INTO recent_locations (host, path, last_seen, use_count) VALUES (?, ?, ?, 2)`,
			selfID, dir, now,
		); err != nil {
			t.Fatal(err)
		}
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	upgraded, err := NewWithDB(dbPath)
	if err != nil {
		t.Fatalf("upgrade to latest schema: %v", err)
	}
	defer upgraded.Close()

	pathsOf := func(profileID string) map[string]bool {
		out := map[string]bool{}
		for _, loc := range upgraded.ForProfile(profileID).GetRecentLocations(20, false) {
			out[loc.Path] = true
		}
		return out
	}

	gotA := pathsOf(profA.ID)
	if !gotA[resolveRecentLocationPath(dirA)] || !gotA[resolveRecentLocationPath(dirShared)] || gotA[resolveRecentLocationPath(dirB)] {
		t.Fatalf("Alpha recent locations = %v, want alpha + shared and not beta", gotA)
	}
	gotB := pathsOf(profB.ID)
	if !gotB[resolveRecentLocationPath(dirB)] || !gotB[resolveRecentLocationPath(dirShared)] || gotB[resolveRecentLocationPath(dirA)] {
		t.Fatalf("Beta recent locations = %v, want beta + shared and not alpha", gotB)
	}

	var emptyHostErr error
	_, emptyHostErr = upgraded.home.db.Exec(`INSERT INTO recent_locations (profile_id, host, path, last_seen) VALUES (?, '', '/tmp/bad', ?)`, profA.ID, now)
	if emptyHostErr == nil || !strings.Contains(emptyHostErr.Error(), "recent_locations.host must name a machine") {
		t.Fatalf("machine_required_recent_locations_insert trigger lost across migration: %v", emptyHostErr)
	}
}
