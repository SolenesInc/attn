package store

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const fileActivityProfileMigrationVersion = 1796690550440126

func TestFileActivityProfileIDMigrationBackfillsPreservesTriggersAndSeparatesProfiles(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "file-activity.db")
	old, err := newStoreAtVersion(dbPath, fileActivityProfileMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	existingProfiles, err := old.ListProfiles(false)
	if err != nil || len(existingProfiles) != 1 {
		t.Fatalf("expected 1 default profile, got %v (err=%v)", existingProfiles, err)
	}
	defProf := existingProfiles[0]
	profA, _ := mustCreateProfile(t, old, "Alpha")
	profB, _ := mustCreateProfile(t, old, "Beta")
	profC, _ := mustCreateProfile(t, old, "Gamma")
	profDeleted, _ := mustCreateProfile(t, old, "Deleted")
	selfID := old.MachineID()

	base := t.TempDir()
	realRootB := filepath.Join(base, "real-beta")
	linkRootB := filepath.Join(base, "link-beta")
	if err := os.MkdirAll(filepath.Join(realRootB, "knowledge"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(realRootB, linkRootB); err != nil {
		t.Fatal(err)
	}
	parentRoot := filepath.Join(base, "parent")
	sharedChild := filepath.Join(parentRoot, "shared")
	deletedRoot := filepath.Join(base, "deleted-nb")
	for _, dir := range []string{sharedChild, deletedRoot} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	defaultRoot := defaultNotebookRoot1796690550440126()
	defaultNote := filepath.Join(defaultRoot, "knowledge", "def.md")
	betaNote := filepath.Join(realRootB, "knowledge", "plan.md")
	nestedSharedNote := filepath.Join(sharedChild, "both.md")
	deletedNote := filepath.Join(deletedRoot, "old.md")

	for _, kv := range [][2]string{
		{profA.ID, parentRoot},
		{profB.ID, linkRootB},
		{profC.ID, sharedChild},
		{profDeleted.ID, deletedRoot},
	} {
		if _, err := old.home.db.Exec(
			`INSERT INTO profile_settings (profile_id, key, value) VALUES (?, 'notebook.root', ?)`,
			kv[0], kv[1],
		); err != nil {
			t.Fatal(err)
		}
	}
	profD, _ := mustCreateProfile(t, old, "Delta")
	if _, err := old.home.db.Exec(
		`INSERT INTO profile_settings (profile_id, key, value) VALUES (?, 'notebook.root', ?)`,
		profD.ID, sharedChild,
	); err != nil {
		t.Fatal(err)
	}
	if _, err := old.home.db.Exec(
		`UPDATE profiles SET deleted_at = '2026-12-01T00:00:00Z' WHERE id = ?`,
		profDeleted.ID,
	); err != nil {
		t.Fatal(err)
	}
	if _, err := old.home.db.Exec(
		`INSERT INTO sessions (id, user_label, directory, created_at, profile_id, host, closed_at) VALUES ('s-alpha', 'Alpha agent', '/work', '', ?, ?, '')`,
		profA.ID, selfID,
	); err != nil {
		t.Fatal(err)
	}
	nowStr := time.Now().Truncate(time.Second).Local().Format(time.RFC3339)
	if _, err := old.home.db.Exec(`
		INSERT INTO file_activity (host, path, source, session_id, last_at, count, use_score) VALUES
			(?, '/work/alpha.md', 'opened', 's-alpha', ?, 2, 2.0),
			(?, ?, 'opened', NULL, ?, 1, 1.0),
			(?, ?, 'opened', NULL, ?, 1, 1.0),
			(?, ?, 'opened', NULL, ?, 1, 1.0),
			(?, ?, 'opened', NULL, ?, 1, 1.0),
			(?, '/shared/legacy.md', 'opened', NULL, ?, 1, 1.0)
	`,
		selfID, nowStr,
		selfID, defaultNote, nowStr,
		selfID, betaNote, nowStr,
		selfID, nestedSharedNote, nowStr,
		selfID, deletedNote, nowStr,
		selfID, nowStr,
	); err != nil {
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	upgraded, err := NewWithDB(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer upgraded.Close()

	profileOf := func(path string) string {
		t.Helper()
		var got string
		if err := upgraded.home.db.QueryRow(`SELECT profile_id FROM file_activity WHERE path = ?`, path).Scan(&got); err != nil {
			t.Fatalf("query profile_id for %s: %v", path, err)
		}
		return got
	}
	if got := profileOf("/work/alpha.md"); got != profA.ID {
		t.Fatalf("alpha.md profile_id = %q, want %q", got, profA.ID)
	}
	if defaultRoot != "" {
		if got := profileOf(defaultNote); got != defProf.ID {
			t.Fatalf("default notebook note profile_id = %q, want %q", got, defProf.ID)
		}
	}
	if got := profileOf(betaNote); got != profB.ID {
		t.Fatalf("symlinked beta note profile_id = %q, want %q", got, profB.ID)
	}
	if got := profileOf(nestedSharedNote); got != "" {
		t.Fatalf("nested shared root note fell through to %q, want empty", got)
	}
	if got := profileOf(deletedNote); got != profDeleted.ID {
		t.Fatalf("soft-deleted profile note profile_id = %q, want %q", got, profDeleted.ID)
	}
	if got := profileOf("/shared/legacy.md"); got != "" {
		t.Fatalf("legacy unowned file in multi-profile db got profile_id = %q, want empty", got)
	}

	var indexName string
	if err := upgraded.home.db.QueryRow(`SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_file_activity_last_at'`).Scan(&indexName); err != nil {
		t.Fatalf("missing idx_file_activity_last_at after migration: %v", err)
	}
	if _, err := upgraded.home.db.Exec(`INSERT INTO file_activity (profile_id, host, path, source, last_at) VALUES (?, '', '/bad.md', 'opened', ?)`, profA.ID, nowStr); err == nil || !strings.Contains(err.Error(), "file_activity.host must name a machine") {
		t.Fatalf("expected insert trigger rejection for empty host, got %v", err)
	}
	if _, err := upgraded.home.db.Exec(`UPDATE file_activity SET host = '' WHERE path = '/work/alpha.md'`); err == nil || !strings.Contains(err.Error(), "file_activity.host must name a machine") {
		t.Fatalf("expected update trigger rejection for empty host, got %v", err)
	}

	now := time.Now().Truncate(time.Second)
	upgraded.RecordFileActivity(FileActivity{ProfileID: "", Host: selfID, Path: "/unowned-new.md", Source: FileActivitySourceOpened, At: now})
	upgraded.RecordFileActivity(FileActivity{ProfileID: profA.ID, Host: selfID, Path: "/shared/readme.md", Source: FileActivitySourceOpened, At: now})
	upgraded.RecordFileActivity(FileActivity{ProfileID: profA.ID, Host: selfID, Path: "/shared/readme.md", Source: FileActivitySourceOpened, At: now})
	upgraded.RecordFileActivity(FileActivity{ProfileID: profB.ID, Host: selfID, Path: "/shared/readme.md", Source: FileActivitySourceOpened, At: now})

	countFor := func(profileID, path string) (int, bool) {
		for _, f := range upgraded.GetRecentFiles(profileID) {
			if f.Path == path {
				return f.Count, true
			}
		}
		return 0, false
	}
	if c, ok := countFor(profA.ID, "/shared/readme.md"); !ok || c != 2 {
		t.Fatalf("profA shared readme count = (%d, %v), want (2, true)", c, ok)
	}
	if c, ok := countFor(profB.ID, "/shared/readme.md"); !ok || c != 1 {
		t.Fatalf("profB shared readme count = (%d, %v), want (1, true)", c, ok)
	}
	if _, ok := countFor(profB.ID, "/work/alpha.md"); ok {
		t.Fatalf("profB unexpectedly saw profA's /work/alpha.md")
	}
	if _, ok := countFor(profA.ID, betaNote); ok {
		t.Fatalf("profA unexpectedly saw profB's %s", betaNote)
	}
	if _, ok := countFor(profA.ID, "/shared/legacy.md"); ok {
		t.Fatalf("profA must not see unowned legacy row")
	}
	if _, ok := countFor(profB.ID, "/shared/legacy.md"); ok {
		t.Fatalf("profB must not see unowned legacy row")
	}
	if _, ok := countFor("", "/unowned-new.md"); ok {
		t.Fatalf("RecordFileActivity must ignore empty ProfileID")
	}
}

func TestFileActivityProfileIDMigrationAssignsSoleProfileOnlyWhenNoDeletedProfilesExist(t *testing.T) {
	soloPath := filepath.Join(t.TempDir(), "single-profile.db")
	old, err := newStoreAtVersion(soloPath, fileActivityProfileMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	profiles, err := old.ListProfiles(false)
	if err != nil || len(profiles) != 1 {
		t.Fatalf("expected 1 default profile, got %v (err=%v)", profiles, err)
	}
	onlyID := profiles[0].ID
	nowStr := time.Now().Truncate(time.Second).Local().Format(time.RFC3339)
	if _, err := old.home.db.Exec(
		`INSERT INTO file_activity (host, path, source, session_id, last_at, count, use_score) VALUES (?, '/solo/note.md', 'opened', NULL, ?, 1, 1.0)`,
		old.MachineID(), nowStr,
	); err != nil {
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}
	upgraded, err := NewWithDB(soloPath)
	if err != nil {
		t.Fatal(err)
	}
	defer upgraded.Close()
	var got string
	if err := upgraded.home.db.QueryRow(`SELECT profile_id FROM file_activity WHERE path = '/solo/note.md'`).Scan(&got); err != nil {
		t.Fatal(err)
	}
	if got != onlyID {
		t.Fatalf("sole profile row got profile_id = %q, want %q", got, onlyID)
	}

	withDeletedPath := filepath.Join(t.TempDir(), "with-deleted-profile.db")
	old2, err := newStoreAtVersion(withDeletedPath, fileActivityProfileMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	gone, _ := mustCreateProfile(t, old2, "Gone")
	if _, err := old2.home.db.Exec(`UPDATE profiles SET deleted_at = '2026-12-01T00:00:00Z' WHERE id = ?`, gone.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := old2.home.db.Exec(
		`INSERT INTO file_activity (host, path, source, session_id, last_at, count, use_score) VALUES (?, '/ambiguous/note.md', 'opened', NULL, ?, 1, 1.0)`,
		old2.MachineID(), nowStr,
	); err != nil {
		t.Fatal(err)
	}
	if err := old2.Close(); err != nil {
		t.Fatal(err)
	}
	upgraded2, err := NewWithDB(withDeletedPath)
	if err != nil {
		t.Fatal(err)
	}
	defer upgraded2.Close()
	var got2 string
	if err := upgraded2.home.db.QueryRow(`SELECT profile_id FROM file_activity WHERE path = '/ambiguous/note.md'`).Scan(&got2); err != nil {
		t.Fatal(err)
	}
	if got2 != "" {
		t.Fatalf("ambiguous row with soft-deleted profile got profile_id = %q, want empty", got2)
	}
}
