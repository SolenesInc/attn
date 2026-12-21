package store

import (
	"context"
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

func TestLegacySingleAttnDBMigratesLosslesslyIntoHomeMachineAndMirrorDB(t *testing.T) {
	dir := t.TempDir()
	legacyPath := filepath.Join(dir, "attn.db")
	homePath := filepath.Join(dir, "home.db")

	old, err := newStoreAtVersion(legacyPath, splitStorageMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	selfID := old.MachineID()
	profile, _ := mustCreateProfile(t, old, "Work")
	now := time.Now().UTC().Truncate(time.Second)

	old.Add(&protocol.Session{ID: "home-s1", Label: "home-s1", Agent: "claude", Directory: "/work/repo", ProfileID: profile.ID}, "home-s1")
	old.SetSetting("theme", "dark")
	old.SetSetting(setting.DisabledPlugins.Key, `["plugin-a"]`)
	old.SetSetting(setting.ProjectsDirectory.Key, "~/dev")
	if _, err := old.KeepApprovalRules(profile.ID, "home-s1", protocol.ApprovalRuleScopeAlways, "bash", []string{"git status"}, now); err != nil {
		t.Fatal(err)
	}
	if !old.AddWorktree(&Worktree{Path: "/work/wt1", Branch: "feat/split", MainRepo: "/work/repo", CreatedAt: now, Origin: WorktreeOriginAttn}) {
		t.Fatal("AddWorktree failed")
	}
	old.MonitorWorktreeRepository("/work/repo")
	if _, err := old.home.db.Exec(`INSERT INTO forgotten_worktree_pins (path, main_repo, pinned_at) VALUES ('/work/old-wt', '/work/repo', '2026-12-01T00:00:00Z')`); err != nil {
		t.Fatal(err)
	}
	old.SetRepoIntegrationBranch("/work/repo", "main", "remote", now)
	old.RecordRepoMergedBranches("/work/repo", []MergedBranch{{Branch: "old-branch", Number: 42}}, now)
	old.AppendWorktreeSweepLog(WorktreeSweepLogEntry{Path: "/work/wt0", MainRepo: "/work/repo", Branch: "old", Action: "removed"}, now)
	if err := old.BeginSavingCheckout(SavedCheckout{Generation: "gen-1", MainRepo: "/work/repo", Path: "/work/wt1", Branch: "feat/split", Ref: "refs/attn/1", Owner: profile.ID}, now); err != nil {
		t.Fatal(err)
	}
	if err := old.SaveAdapterTerminal("term-1", "codex"); err != nil {
		t.Fatal(err)
	}
	if err := old.SaveSupervisedPark(SupervisedPark{Child: "pty-host", ParkedAt: now}); err != nil {
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	s, upgrade, err := Open(homePath)
	if err != nil {
		t.Fatalf("Open(home.db) migrating legacy attn.db: %v", err)
	}
	defer s.Close()

	if !fileExists(homePath) {
		t.Fatal("home.db was not created")
	}
	if !fileExists(MachineDBPath(homePath)) {
		t.Fatal("machine.db was not created")
	}
	if fileExists(MirrorDBPath(homePath)) {
		t.Fatal("mirror.db should not be created on a Home with no copied rows")
	}
	if fileExists(legacyPath) {
		t.Fatal("legacy attn.db should be removed after migration and backup")
	}
	if upgrade.BackupPath == "" || !fileExists(upgrade.BackupPath) {
		t.Fatalf("pre-migration backup missing: %+v", upgrade)
	}
	if s.MachineID() != selfID {
		t.Fatalf("MachineID changed across split migration: %q -> %q", selfID, s.MachineID())
	}
	if got := s.Get("home-s1"); got == nil || got.Label != "home-s1" {
		t.Fatalf("home session lost: %+v", got)
	}
	if got := s.GetSetting("theme"); got != "dark" {
		t.Errorf("theme = %q, want dark", got)
	}
	if got := s.GetSetting(setting.DisabledPlugins.Key); got != `["plugin-a"]` {
		t.Errorf("disabled_plugins = %q, want [\"plugin-a\"]", got)
	}
	if got := s.GetSetting(setting.ProjectsDirectory.Key); got != "~/dev" {
		t.Errorf("projects_directory = %q, want ~/dev", got)
	}
	if rules, err := s.ApprovalRules(profile.ID); err != nil || len(rules) != 1 || rules[0].Pattern != "git status" {
		t.Errorf("approval rules = %+v, %v", rules, err)
	}
	if wt := s.GetWorktree("/work/wt1"); wt == nil || wt.Branch != "feat/split" {
		t.Errorf("worktree = %+v", wt)
	}
	if repos := s.MonitoredWorktreeRepositories(); len(repos) != 1 || repos[0] != "/work/repo" {
		t.Errorf("monitored repos = %v", repos)
	}
	if ib := s.RepoIntegrationBranch("/work/repo"); ib == nil || ib.Branch != "main" {
		t.Errorf("integration branch = %+v", ib)
	}
	if merged := s.RepoMergedBranches("/work/repo"); merged["old-branch"].Number != 42 {
		t.Errorf("merged branches = %+v", merged)
	}
	if entries, _ := s.WorktreeSweepLog("/work/repo", 10); len(entries) != 1 || entries[0].Path != "/work/wt0" {
		t.Errorf("sweep log = %+v", entries)
	}
	if saved, err := s.SavedCheckouts("/work/repo"); err != nil || len(saved) != 1 || saved[0].Generation != "gen-1" {
		t.Errorf("saved checkouts = %+v, %v", saved, err)
	}
	if owner, ok, err := s.AdapterTerminalOwner("term-1"); err != nil || !ok || owner != "codex" {
		t.Errorf("adapter terminal = %q, %v, %v", owner, ok, err)
	}
	if park, ok, err := s.GetSupervisedPark("pty-host"); err != nil || !ok || park.Child != "pty-host" {
		t.Errorf("supervised park = %+v, %v, %v", park, ok, err)
	}

	for _, table := range legacyMachineTables {
		exists, err := dbTableExists(s.home.db, table)
		if err != nil || exists {
			t.Errorf("home.db still has machine table %q (exists=%v, err=%v)", table, exists, err)
		}
	}
	var homeProjCount int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM settings WHERE key = ?`, setting.ProjectsDirectory.Key).Scan(&homeProjCount); err != nil || homeProjCount != 0 {
		t.Errorf("home.db:settings holds machine setting projects_directory (count=%d, err=%v)", homeProjCount, err)
	}
	var homeDisabledCount int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM settings WHERE key = ?`, setting.DisabledPlugins.Key).Scan(&homeDisabledCount); err != nil || homeDisabledCount != 0 {
		t.Errorf("home.db:settings holds machine setting disabled_plugins (count=%d, err=%v)", homeDisabledCount, err)
	}
	var machineDisabled string
	if err := s.machine.db.QueryRow(`SELECT value FROM machine_settings WHERE key = ?`, setting.DisabledPlugins.Key).Scan(&machineDisabled); err != nil || machineDisabled != `["plugin-a"]` {
		t.Errorf("machine.db:machine_settings disabled_plugins = (%q, %v), want [\"plugin-a\"]", machineDisabled, err)
	}

	lift := s.Fence()
	if err := s.SetSettingChecked("theme", "light"); err == nil {
		t.Errorf("home setting write succeeded while home is fenced, want refusal")
	}
	if got := s.GetSetting("theme"); got != "dark" {
		t.Errorf("home setting changed while fenced: got %q, want dark", got)
	}
	if err := s.SetSettingChecked(setting.ProjectsDirectory.Key, "~/other"); err != nil {
		t.Errorf("machine setting write should succeed while home is fenced: %v", err)
	}
	if err := s.SetSettingChecked(setting.DisabledPlugins.Key, `["plugin-b"]`); err != nil {
		t.Errorf("disabled_plugins machine setting write should succeed while home is fenced: %v", err)
	}
	if err := s.SaveAdapterTerminal("term-2", "claude"); err != nil {
		t.Errorf("machine table write should succeed while home is fenced: %v", err)
	}
	lift()
}

func TestLegacyOutpostAttnDBMigratesCopiedRowsIntoMirrorDB(t *testing.T) {
	dir := t.TempDir()
	legacyPath := filepath.Join(dir, "attn.db")
	homePath := filepath.Join(dir, "home.db")

	old, err := newStoreAtVersion(legacyPath, splitStorageMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	selfID := old.MachineID()
	old.SetSetting(setting.ProjectsDirectory.Key, "~/outpost-projects")
	if err := old.SaveAdapterTerminal("outpost-term", "codex"); err != nil {
		t.Fatal(err)
	}
	if err := transactWritingCopies(context.Background(), old.home.db, func(tx *sql.Tx) error {
		if _, err := tx.Exec(`INSERT INTO sessions (id, user_label, directory, created_at, profile_id, host, copied_from, closed_at) VALUES ('copied-s', 'Copied', '/work', '2026-12-01T00:00:00Z', 'p1', ?, 'home-1', '')`, selfID); err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('copied-t', 'copied-s')`); err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO session_runtime (session_id, state, home_id, live, agent) VALUES ('copied-s', 'working', 'home-1', 1, 'claude')`); err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO settings (key, value, copied_from) VALUES ('theme', 'light', 'home-1')`); err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at, copied_from) VALUES ('rule-1', 'p1', 'bash', 'make test', 'always', 'copied-s', '2026-12-01T00:00:00Z', 'home-1')`); err != nil {
			return err
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	s, _, err := Open(homePath)
	if err != nil {
		t.Fatalf("Open(home.db) migrating outpost attn.db: %v", err)
	}
	if !fileExists(MirrorDBPath(homePath)) {
		t.Fatal("mirror.db was not created for outpost with copied rows")
	}
	for _, table := range []string{"sessions", "terminal_bindings", "session_runtime", "approval_rules"} {
		var count int
		if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM ` + table).Scan(&count); err != nil || count != 0 {
			t.Errorf("home.db.%s holds %d rows after outpost migration, want 0 (err=%v)", table, count, err)
		}
	}
	if got := s.Get("copied-s"); got == nil || got.Label != "Copied" || got.State != protocol.SessionStateWorking {
		t.Fatalf("mirrored session after upgrade = %+v", got)
	}
	if rt := s.SessionRuntimeRecords("copied-s"); rt.HomeID != "home-1" || !rt.Live || rt.Agent != "claude" {
		t.Fatalf("mirrored runtime records = %+v", rt)
	}
	if got := s.CopiedSetting("theme", "home-1"); got != "light" {
		t.Fatalf("mirrored theme = %q, want light", got)
	}
	if rules, err := s.ApprovalRules("p1"); err != nil || len(rules) != 1 || rules[0].ID != "rule-1" {
		t.Fatalf("mirrored approval rules = %+v, %v", rules, err)
	}
	if got := s.GetSetting(setting.ProjectsDirectory.Key); got != "~/outpost-projects" {
		t.Fatalf("outpost machine projects_directory = %q, want ~/outpost-projects", got)
	}
	if owner, ok, err := s.AdapterTerminalOwner("outpost-term"); err != nil || !ok || owner != "codex" {
		t.Fatalf("outpost machine adapter terminal = %q, %v, %v", owner, ok, err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}

	reopened, _, err := Open(homePath)
	if err != nil {
		t.Fatal(err)
	}
	defer reopened.Close()
	if got := reopened.Get("copied-s"); got == nil || got.Label != "Copied" {
		t.Fatalf("mirrored session lost on reopen: %+v", got)
	}
	if err := reopened.DropCopyNotFrom(""); err != nil {
		t.Fatal(err)
	}
	if reopened.Get("copied-s") != nil || reopened.CopiedSetting("theme", "home-1") != "" {
		t.Fatal("DropCopyNotFrom did not clear mirror.db")
	}
	if owner, ok, err := reopened.AdapterTerminalOwner("outpost-term"); err != nil || !ok || owner != "codex" {
		t.Fatalf("DropCopyNotFrom touched machine.db: %q, %v, %v", owner, ok, err)
	}
}

func TestRestoringPreSplitHomeBackupPreservesLiveMachineDB(t *testing.T) {
	dir := t.TempDir()
	homePath := filepath.Join(dir, "home.db")
	backupPath := filepath.Join(t.TempDir(), "pre-split-backup.db")

	backupStore, err := newStoreAtVersion(backupPath, splitStorageMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	backupStore.SetSetting("theme", "restored")
	backupStore.SetSetting(setting.ProjectsDirectory.Key, "~/stale")
	if err := backupStore.SaveAdapterTerminal("stale-term", "claude"); err != nil {
		t.Fatal(err)
	}
	if err := backupStore.Close(); err != nil {
		t.Fatal(err)
	}

	live, err := NewWithDB(homePath)
	if err != nil {
		t.Fatal(err)
	}
	liveID := live.MachineID()
	live.SetSetting("theme", "current")
	live.SetSetting(setting.ProjectsDirectory.Key, "~/live")
	if err := live.SaveAdapterTerminal("live-term", "codex"); err != nil {
		t.Fatal(err)
	}
	if err := live.Close(); err != nil {
		t.Fatal(err)
	}

	removeSQLiteFiles(homePath)
	if err := copyFilePrivate(backupPath, homePath); err != nil {
		t.Fatal(err)
	}

	reopened, _, err := Open(homePath)
	if err != nil {
		t.Fatalf("Open restored pre-split backup: %v", err)
	}
	defer reopened.Close()

	if reopened.MachineID() != liveID {
		t.Errorf("MachineID = %q, want live machine ID %q", reopened.MachineID(), liveID)
	}
	if got := reopened.GetSetting("theme"); got != "restored" {
		t.Errorf("home setting theme = %q, want restored", got)
	}
	if got := reopened.GetSetting(setting.ProjectsDirectory.Key); got != "~/live" {
		t.Errorf("machine setting projects_directory = %q, want live ~/live", got)
	}
	if owner, ok, err := reopened.AdapterTerminalOwner("live-term"); err != nil || !ok || owner != "codex" {
		t.Errorf("live adapter terminal clobbered: %q, %v, %v", owner, ok, err)
	}
	if _, ok, err := reopened.AdapterTerminalOwner("stale-term"); err != nil || ok {
		t.Errorf("stale backup adapter terminal leaked into machine.db: ok=%v err=%v", ok, err)
	}
}

func TestCheckSchemaInspectsLegacyAttnDBWhenHomeDBMissing(t *testing.T) {
	dir := t.TempDir()
	legacyPath := filepath.Join(dir, "attn.db")
	db, err := OpenDB(legacyPath)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO schema_migrations (version, applied_at) VALUES (9999999999999999, datetime('now'))`); err != nil {
		db.Close()
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	err = CheckSchema(filepath.Join(dir, "home.db"))
	if err == nil || !strings.Contains(err.Error(), "9999999999999999") {
		t.Fatalf("CheckSchema(home.db) with newer legacy attn.db = %v, want error naming 9999999999999999", err)
	}
	if _, statErr := os.Stat(filepath.Join(dir, "home.db")); !errors.Is(statErr, os.ErrNotExist) {
		t.Fatalf("CheckSchema created home.db: %v", statErr)
	}
}

func TestMirroredSessionsAppearInLedgerAndDirectoryUses(t *testing.T) {
	outpost, err := NewWithDB(filepath.Join(t.TempDir(), "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer outpost.Close()

	now := time.Now().UTC().Truncate(time.Second)
	rows := []protocol.CopyRow{
		{
			Table: protocol.CopyTableSessions,
			Key:   "mir-1",
			Columns: protocol.RecordUnknown{
				"id":         "mir-1",
				"user_label": "first",
				"agent":      "shell",
				"directory":  "/srv/repo-a",
				"profile_id": "prof-1",
				"host":       outpost.MachineID(),
				"last_seen":  now.Add(-time.Minute).Format(time.RFC3339Nano),
			},
		},
		{
			Table: protocol.CopyTableSessions,
			Key:   "mir-2",
			Columns: protocol.RecordUnknown{
				"id":              "mir-2",
				"user_label":      "second",
				"agent":           "shell",
				"directory":       "/srv/repo-b",
				"profile_id":      "prof-1",
				"host":            outpost.MachineID(),
				"last_seen":       now.Format(time.RFC3339Nano),
				"activity":        "building",
				"activity_at":     now.Format(time.RFC3339Nano),
				"activity_cursor": "cur-1",
			},
		},
	}
	if err := outpost.ApplyCopy(context.Background(), "home-1", rows); err != nil {
		t.Fatal(err)
	}

	page, err := outpost.SessionLedger(SessionLedgerQuery{Scope: SessionLedgerLive, Limit: 1, Facets: true})
	if err != nil {
		t.Fatalf("SessionLedger page 1: %v", err)
	}
	if len(page.Entries) != 1 || page.Entries[0].ID != "mir-2" || page.Omitted != 1 || page.NextBefore != "mir-2" {
		t.Fatalf("page 1 = %+v, want mir-2 with omitted=1 next=mir-2", page)
	}
	if page.Facets == nil || len(page.Facets.Profiles) != 1 || page.Facets.Profiles[0].Count != 2 {
		t.Fatalf("page 1 facets = %+v, want 1 profile with count 2", page.Facets)
	}

	page2, err := outpost.SessionLedger(SessionLedgerQuery{Scope: SessionLedgerLive, Limit: 10, Before: page.NextBefore})
	if err != nil {
		t.Fatalf("SessionLedger page 2: %v", err)
	}
	if len(page2.Entries) != 1 || page2.Entries[0].ID != "mir-1" || page2.Omitted != 0 {
		t.Fatalf("page 2 = %+v, want mir-1", page2)
	}

	if entry := outpost.SessionLedgerEntry("mir-2"); entry == nil || entry.Directory != "/srv/repo-b" {
		t.Fatalf("SessionLedgerEntry(mir-2) = %+v", entry)
	}
	if act := outpost.GetSessionActivity("mir-2"); act.Line != "building" || act.Cursor != "cur-1" {
		t.Fatalf("GetSessionActivity(mir-2) = %+v", act)
	}

	uses, err := outpost.SessionDirectoryUses()
	if err != nil {
		t.Fatalf("SessionDirectoryUses: %v", err)
	}
	dirs := map[string]bool{}
	for _, use := range uses {
		dirs[use.Directory] = true
	}
	if !dirs["/srv/repo-a"] || !dirs["/srv/repo-b"] {
		t.Fatalf("SessionDirectoryUses = %+v, want /srv/repo-a and /srv/repo-b", uses)
	}
}

func TestDisabledPluginsMigratesFromSplitHomeDBIntoMachineDB(t *testing.T) {
	dir := t.TempDir()
	homePath := filepath.Join(dir, "home.db")

	old, err := newStoreAtVersion(homePath, moveDisabledPluginsMigrationVersion-1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := old.home.db.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, setting.DisabledPlugins.Key, `["legacy-plugin"]`); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	s, _, err := Open(homePath)
	if err != nil {
		t.Fatalf("Open(home.db) upgrading disabled_plugins: %v", err)
	}
	defer s.Close()

	if got := s.GetSetting(setting.DisabledPlugins.Key); got != `["legacy-plugin"]` {
		t.Fatalf("GetSetting(disabled_plugins) = %q, want [\"legacy-plugin\"]", got)
	}
	var homeCount int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM settings WHERE key = ?`, setting.DisabledPlugins.Key).Scan(&homeCount); err != nil || homeCount != 0 {
		t.Fatalf("home.db still has disabled_plugins (count=%d, err=%v)", homeCount, err)
	}
	var machineVal string
	if err := s.machine.db.QueryRow(`SELECT value FROM machine_settings WHERE key = ?`, setting.DisabledPlugins.Key).Scan(&machineVal); err != nil || machineVal != `["legacy-plugin"]` {
		t.Fatalf("machine.db disabled_plugins = (%q, %v), want [\"legacy-plugin\"]", machineVal, err)
	}
}

func TestMachineDBVersionedMigrationsUpgradeAndRefuseFutureVersion(t *testing.T) {
	dir := t.TempDir()
	machinePath := filepath.Join(dir, MachineDBFileName)

	db, err := openMachineDBWithMigrations(machinePath, machineMigrations)
	if err != nil {
		t.Fatalf("open v1 machine.db: %v", err)
	}
	if _, err := db.Exec(`INSERT INTO machine_settings (key, value) VALUES ('k', 'v1')`); err != nil {
		db.Close()
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	v2Migs := append(append([]auxMigration(nil), machineMigrations...), auxMigration{
		version: 2,
		desc:    "add test marker column",
		sql:     `CREATE TABLE machine_v2_marker (id INTEGER PRIMARY KEY); INSERT INTO machine_v2_marker (id) VALUES (1);`,
	})
	db2, err := openMachineDBWithMigrations(machinePath, v2Migs)
	if err != nil {
		t.Fatalf("upgrade machine.db v1 -> v2: %v", err)
	}
	var marker int
	if err := db2.QueryRow(`SELECT COUNT(*) FROM machine_v2_marker`).Scan(&marker); err != nil || marker != 1 {
		db2.Close()
		t.Fatalf("machine.db v2 migration did not run: count=%d err=%v", marker, err)
	}
	var val string
	if err := db2.QueryRow(`SELECT value FROM machine_settings WHERE key = 'k'`).Scan(&val); err != nil || val != "v1" {
		db2.Close()
		t.Fatalf("machine.db v1 data lost across upgrade: val=%q err=%v", val, err)
	}
	if err := db2.Close(); err != nil {
		t.Fatal(err)
	}

	if _, err := openMachineDB(machinePath); err == nil || !errors.Is(err, errAuxSchemaUnsupported) || !strings.Contains(err.Error(), "2") {
		t.Fatalf("openMachineDB on future v2 = %v, want unsupported version 2 error", err)
	}
	homePath := filepath.Join(dir, HomeDBFileName)
	if err := CheckSchema(homePath); err == nil || !errors.Is(err, errAuxSchemaUnsupported) || !strings.Contains(err.Error(), "2") {
		t.Fatalf("CheckSchema on future v2 machine.db = %v, want unsupported version 2 error", err)
	}
}

func TestMirrorDBVersionedMigrationsUpgradeAndRebuildOnSchemaMismatch(t *testing.T) {
	t.Run("ordered-upgrade", func(t *testing.T) {
		mirrorPath := filepath.Join(t.TempDir(), MirrorDBFileName)
		db, err := openMirrorDBWithMigrations(mirrorPath, nil, mirrorMigrations)
		if err != nil {
			t.Fatalf("open v1 mirror.db: %v", err)
		}
		if _, err := db.Exec(`INSERT INTO mirror_meta (singleton, home_id) VALUES (1, 'home-a')`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}

		v2Migs := append(append([]auxMigration(nil), mirrorMigrations...), auxMigration{
			version: 2,
			desc:    "add mirror v2 table",
			sql:     `CREATE TABLE mirror_v2_marker (id INTEGER PRIMARY KEY); INSERT INTO mirror_v2_marker (id) VALUES (1);`,
		})
		db2, err := openMirrorDBWithMigrations(mirrorPath, nil, v2Migs)
		if err != nil {
			t.Fatalf("upgrade mirror.db v1 -> v2: %v", err)
		}
		defer db2.Close()
		var homeID string
		if err := db2.QueryRow(`SELECT home_id FROM mirror_meta WHERE singleton = 1`).Scan(&homeID); err != nil || homeID != "home-a" {
			t.Fatalf("mirror_meta lost across ordered upgrade: home_id=%q err=%v", homeID, err)
		}
		var marker int
		if err := db2.QueryRow(`SELECT COUNT(*) FROM mirror_v2_marker`).Scan(&marker); err != nil || marker != 1 {
			t.Fatalf("mirror.db v2 migration did not run: count=%d err=%v", marker, err)
		}
	})

	t.Run("rebuilds-on-future-version", func(t *testing.T) {
		mirrorPath := filepath.Join(t.TempDir(), MirrorDBFileName)
		db, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.Exec(`INSERT INTO mirror_meta (singleton, home_id) VALUES (1, 'stale-home')`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if _, err := db.Exec(`INSERT INTO schema_migrations (version, applied_at) VALUES (999, datetime('now'))`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}

		rebuilt, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatalf("openMirrorDB on future version should rebuild cleanly, got: %v", err)
		}
		defer rebuilt.Close()

		var maxVersion int
		if err := rebuilt.QueryRow(`SELECT MAX(version) FROM schema_migrations`).Scan(&maxVersion); err != nil || maxVersion != LatestMirrorSchemaVersion() {
			t.Fatalf("rebuilt mirror.db schema version = (%d, %v), want %d", maxVersion, err, LatestMirrorSchemaVersion())
		}
		var homeID string
		if err := rebuilt.QueryRow(`SELECT home_id FROM mirror_meta`).Scan(&homeID); err != nil || homeID != "stale-home" {
			t.Fatalf("rebuilt mirror.db names home %q (%v), want the stale-home it held before", homeID, err)
		}
	})

	t.Run("rebuilds-on-unversioned-legacy-mirror", func(t *testing.T) {
		mirrorPath := filepath.Join(t.TempDir(), MirrorDBFileName)
		raw, err := connectAuxSQLite(mirrorPath, nil)
		if err != nil {
			t.Fatal(err)
		}
		if err := applyCanonicalMirrorSchema(raw); err != nil {
			raw.Close()
			t.Fatal(err)
		}
		if _, err := raw.Exec(`INSERT INTO mirror_meta (singleton, home_id) VALUES (1, 'unversioned-home')`); err != nil {
			raw.Close()
			t.Fatal(err)
		}
		if err := raw.Close(); err != nil {
			t.Fatal(err)
		}

		rebuilt, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatalf("openMirrorDB on unversioned mirror.db should rebuild cleanly, got: %v", err)
		}
		defer rebuilt.Close()

		var maxVersion int
		if err := rebuilt.QueryRow(`SELECT MAX(version) FROM schema_migrations`).Scan(&maxVersion); err != nil || maxVersion != LatestMirrorSchemaVersion() {
			t.Fatalf("rebuilt mirror.db schema version = (%d, %v), want %d", maxVersion, err, LatestMirrorSchemaVersion())
		}
		var homeID string
		if err := rebuilt.QueryRow(`SELECT home_id FROM mirror_meta`).Scan(&homeID); err != nil || homeID != "unversioned-home" {
			t.Fatalf("rebuilt mirror.db names home %q (%v), want the unversioned-home it held before", homeID, err)
		}
	})

	t.Run("rebuilds-on-column-drift", func(t *testing.T) {
		mirrorPath := filepath.Join(t.TempDir(), MirrorDBFileName)
		db, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.Exec(`INSERT INTO mirror_meta (singleton, home_id) VALUES (1, 'drifted-home')`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if _, err := db.Exec(`ALTER TABLE approval_rules DROP COLUMN made_at`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}

		rebuilt, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatalf("openMirrorDB on drifted mirror.db should rebuild cleanly, got: %v", err)
		}
		defer rebuilt.Close()

		if err := verifyMirrorSchemaParity(rebuilt); err != nil {
			t.Fatalf("rebuilt mirror.db failed parity check: %v", err)
		}
		var homeID string
		if err := rebuilt.QueryRow(`SELECT home_id FROM mirror_meta`).Scan(&homeID); err != nil || homeID != "drifted-home" {
			t.Fatalf("rebuilt mirror.db names home %q (%v), want the drifted-home it held before", homeID, err)
		}
	})

	t.Run("rebuilds-on-index-drift", func(t *testing.T) {
		mirrorPath := filepath.Join(t.TempDir(), MirrorDBFileName)
		db, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.Exec(`INSERT INTO mirror_meta (singleton, home_id) VALUES (1, 'index-drifted-home')`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if _, err := db.Exec(`INSERT INTO sessions (id, user_label, directory) VALUES ('chat-1', 'Fix the flaky test', '/work/shop');
			INSERT INTO session_runtime (session_id, state, agent_driver_run_id, session_cost_json, turn_opened_at) VALUES ('chat-1', 'idle', 'chat-1', '{"sources":{}}', '2026-12-21T02:48:52Z')`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if _, err := db.Exec(`DROP INDEX approval_rules_once`); err != nil {
			db.Close()
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}

		rebuilt, err := openMirrorDB(mirrorPath, nil)
		if err != nil {
			t.Fatalf("openMirrorDB on index-drifted mirror.db should rebuild cleanly, got: %v", err)
		}
		defer rebuilt.Close()

		if err := verifyMirrorSchemaParity(rebuilt); err != nil {
			t.Fatalf("rebuilt mirror.db failed parity check: %v", err)
		}
		var homeID string
		if err := rebuilt.QueryRow(`SELECT home_id FROM mirror_meta`).Scan(&homeID); err != nil || homeID != "index-drifted-home" {
			t.Fatalf("rebuilt mirror.db names home %q (%v), want the index-drifted-home it held before", homeID, err)
		}
		var state, run, cost, opened string
		if err := rebuilt.QueryRow(`SELECT state, agent_driver_run_id, session_cost_json, turn_opened_at FROM sessions_with_runtime WHERE id = 'chat-1'`).Scan(&state, &run, &cost, &opened); err != nil {
			t.Fatalf("rebuilt mirror.db lost the chat: %v", err)
		}
		if state != "idle" || run != "chat-1" || cost != `{"sources":{}}` || opened != "2026-12-21T02:48:52Z" {
			t.Fatalf("rebuilt mirror.db holds state %q, run %q, cost %q, turn opened %q; want what the outpost knew before", state, run, cost, opened)
		}
	})
}

func TestMirrorSchemaParityWithMigratedHomeDB(t *testing.T) {
	dir := t.TempDir()
	homeStore, err := NewWithDB(filepath.Join(dir, HomeDBFileName))
	if err != nil {
		t.Fatal(err)
	}
	defer homeStore.Close()

	mirrorDB, err := openMirrorDB(filepath.Join(dir, MirrorDBFileName), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer mirrorDB.Close()

	for _, spec := range mirrorTableSpecs {
		homeCols, err := readTableColumnInfo(homeStore.home.db, spec.name)
		if err != nil {
			t.Fatalf("read home columns for %s: %v", spec.name, err)
		}
		mirrorCols, err := readTableColumnInfo(mirrorDB, spec.name)
		if err != nil {
			t.Fatalf("read mirror columns for %s: %v", spec.name, err)
		}
		if len(homeCols) != len(mirrorCols) {
			t.Fatalf("table %s column count mismatch: mirror=%d home=%d", spec.name, len(mirrorCols), len(homeCols))
		}
		for i := range homeCols {
			if homeCols[i] != mirrorCols[i] {
				t.Errorf("table %s column %d mismatch: mirror=%+v home=%+v", spec.name, i, mirrorCols[i], homeCols[i])
			}
		}

		readIndexes := func(db *sql.DB) map[string]string {
			rows, err := db.Query(`SELECT name, sql FROM sqlite_master WHERE type = 'index' AND tbl_name = ? AND sql IS NOT NULL ORDER BY name`, spec.name)
			if err != nil {
				t.Fatalf("read indexes for %s: %v", spec.name, err)
			}
			defer rows.Close()
			out := map[string]string{}
			for rows.Next() {
				var name, def string
				if err := rows.Scan(&name, &def); err != nil {
					t.Fatal(err)
				}
				out[name] = def
			}
			return out
		}
		homeIdx := readIndexes(homeStore.home.db)
		mirrorIdx := readIndexes(mirrorDB)
		if len(homeIdx) != len(mirrorIdx) {
			t.Errorf("table %s index count mismatch: mirror=%v home=%v", spec.name, mirrorIdx, homeIdx)
		}
		for name, def := range homeIdx {
			if mirrorIdx[name] != def {
				t.Errorf("table %s index %s mismatch:\nmirror: %s\nhome:   %s", spec.name, name, mirrorIdx[name], def)
			}
		}
	}

	var homeView, mirrorView string
	if err := homeStore.home.db.QueryRow(`SELECT sql FROM sqlite_master WHERE type = 'view' AND name = 'sessions_with_runtime'`).Scan(&homeView); err != nil {
		t.Fatalf("read home sessions_with_runtime view: %v", err)
	}
	if err := mirrorDB.QueryRow(`SELECT sql FROM sqlite_master WHERE type = 'view' AND name = 'sessions_with_runtime'`).Scan(&mirrorView); err != nil {
		t.Fatalf("read mirror sessions_with_runtime view: %v", err)
	}
	if strings.TrimSpace(homeView) != strings.TrimSpace(mirrorView) {
		t.Fatalf("sessions_with_runtime view mismatch:\nmirror: %s\nhome:   %s", mirrorView, homeView)
	}

	homeViewCols, err := readTableColumnInfo(homeStore.home.db, "sessions_with_runtime")
	if err != nil {
		t.Fatalf("read home view columns: %v", err)
	}
	mirrorViewCols, err := readTableColumnInfo(mirrorDB, "sessions_with_runtime")
	if err != nil {
		t.Fatalf("read mirror view columns: %v", err)
	}
	if len(homeViewCols) != len(mirrorViewCols) {
		t.Fatalf("sessions_with_runtime column count mismatch: mirror=%d home=%d", len(mirrorViewCols), len(homeViewCols))
	}
	for i := range homeViewCols {
		if homeViewCols[i].name != mirrorViewCols[i].name {
			t.Errorf("sessions_with_runtime col %d: mirror=%q home=%q", i, mirrorViewCols[i].name, homeViewCols[i].name)
		}
	}

	for name, db := range map[string]*sql.DB{"home": homeStore.home.db, "mirror": mirrorDB} {
		if _, err := db.Exec(`INSERT INTO sessions (id, user_label, directory, agent, created_at, profile_id, host) VALUES ('parity-s1', 'Parity', '/work', 'claude', '2026-12-21T00:00:00Z', 'p1', ?)`, homeStore.Machine().MachineID()); err != nil {
			t.Fatalf("%s insert session: %v", name, err)
		}
		if _, err := db.Exec(`INSERT INTO session_runtime (session_id, state, harness_title, live) VALUES ('parity-s1', 'working', 'Checking', 1)`); err != nil {
			t.Fatalf("%s insert runtime: %v", name, err)
		}
		var state, title string
		if err := db.QueryRow(`SELECT state, harness_title FROM sessions_with_runtime WHERE id = 'parity-s1'`).Scan(&state, &title); err != nil {
			t.Fatalf("%s query sessions_with_runtime: %v", name, err)
		}
		if state != "working" || title != "Checking" {
			t.Fatalf("%s sessions_with_runtime returned (%q, %q), want (working, Checking)", name, state, title)
		}
	}
}

func TestSplitStoreHandlesIsolateHomeFencingMachineAndMirror(t *testing.T) {
	s, err := NewWithDB(filepath.Join(t.TempDir(), HomeDBFileName))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	now := time.Now().UTC().Truncate(time.Second)
	profile, _ := mustCreateProfile(t, s, "Work")
	if err := s.Home().SetSettingChecked("theme", "dark"); err != nil {
		t.Fatalf("Home().SetSettingChecked before fence: %v", err)
	}
	if err := s.AddChecked(&protocol.Session{ID: "home-own", Agent: "claude", Directory: "/work/home", ProfileID: profile.ID}, "HomeOwn"); err != nil {
		t.Fatalf("AddChecked home session: %v", err)
	}

	lift := s.Home().Fence()
	if !s.Home().Fenced() {
		t.Fatal("Home().Fenced() = false after Home().Fence()")
	}
	if err := s.Home().SetSettingChecked("theme", "light"); err == nil {
		t.Fatal("Home().SetSettingChecked succeeded while fenced")
	}
	if err := s.AddChecked(&protocol.Session{ID: "home-blocked", Agent: "claude", Directory: "/work/home", ProfileID: profile.ID}, "Blocked"); err == nil {
		t.Fatal("Home session write succeeded while fenced")
	}

	if err := s.Machine().SetSetting(setting.ProjectsDirectory.Key, "~/machine-projects"); err != nil {
		t.Fatalf("Machine().SetSetting failed while Home fenced: %v", err)
	}
	if got, ok := s.Machine().GetSetting(setting.ProjectsDirectory.Key); !ok || got != "~/machine-projects" {
		t.Fatalf("Machine().GetSetting = (%q, %v), want (~/machine-projects, true)", got, ok)
	}
	if !s.Machine().AddWorktree(&Worktree{Path: "/work/wt-fenced", Branch: "feat/fenced", MainRepo: "/work/repo", CreatedAt: now, Origin: WorktreeOriginAttn}) {
		t.Fatal("Machine().AddWorktree failed while Home fenced")
	}
	if err := s.Machine().BeginSavingCheckout(SavedCheckout{Generation: "gen-fenced", MainRepo: "/work/repo", Path: "/work/wt-fenced", Branch: "feat/fenced", Ref: "refs/attn/fenced", Owner: profile.ID}, now); err != nil {
		t.Fatalf("Machine().BeginSavingCheckout failed while Home fenced: %v", err)
	}
	if err := s.Machine().SaveAdapterTerminal("term-fenced", "codex"); err != nil {
		t.Fatalf("Machine().SaveAdapterTerminal failed while Home fenced: %v", err)
	}
	if err := s.Machine().SaveSupervisedPark(SupervisedPark{Child: "pty-host", ParkedAt: now}); err != nil {
		t.Fatalf("Machine().SaveSupervisedPark failed while Home fenced: %v", err)
	}

	rows := []protocol.CopyRow{
		{
			Table: protocol.CopyTableSessions,
			Key:   "mir-fenced",
			Seq:   1,
			Columns: protocol.RecordUnknown{
				"id":         "mir-fenced",
				"user_label": "Mirrored",
				"agent":      "claude",
				"directory":  "/srv/mir",
				"profile_id": profile.ID,
				"host":       s.Machine().MachineID(),
				"created_at": now.Format(time.RFC3339Nano),
			},
		},
		{
			Table: protocol.CopyTableTerminalBindings,
			Key:   "term-mir",
			Seq:   1,
			Columns: protocol.RecordUnknown{
				"terminal_id": "term-mir",
				"session_id":  "mir-fenced",
			},
		},
		{
			Table: protocol.CopyTableSettings,
			Key:   "theme",
			Seq:   1,
			Columns: protocol.RecordUnknown{
				"key":   "theme",
				"value": "solarized",
			},
		},
		{
			Table: protocol.CopyTableApprovalRules,
			Key:   "rule-mir",
			Seq:   1,
			Columns: protocol.RecordUnknown{
				"id":         "rule-mir",
				"profile_id": profile.ID,
				"tool":       "bash",
				"pattern":    "go test",
				"scope":      "always",
				"made_in":    "mir-fenced",
				"made_at":    now.Format(time.RFC3339Nano),
			},
		},
	}
	if err := s.Mirror().ApplyCopy(context.Background(), "home-alpha", rows); err != nil {
		t.Fatalf("Mirror().ApplyCopy failed while Home fenced: %v", err)
	}
	if !s.Mirror().Active() || s.Mirror().HomeID() != "home-alpha" || !s.Mirror().HasSession("mir-fenced") {
		t.Fatalf("Mirror() state after ApplyCopy: active=%v homeID=%q hasSession=%v", s.Mirror().Active(), s.Mirror().HomeID(), s.Mirror().HasSession("mir-fenced"))
	}
	if got := s.Mirror().CopiedSetting("theme", "home-alpha"); got != "solarized" {
		t.Fatalf("Mirror().CopiedSetting(theme) = %q, want solarized", got)
	}
	if !s.SaveSessionRuntime("mir-fenced", SessionRuntimeState{Live: true, State: protocol.SessionStateWorking, Since: now, Updated: now}) {
		t.Fatal("SaveSessionRuntime on mirrored session failed while Home fenced")
	}
	if !s.Mirror().HasRuntime("mir-fenced") {
		t.Fatal("Mirror().HasRuntime(mir-fenced) = false after runtime save")
	}
	if adopted, err := s.Mirror().AdoptCopySource("home-alpha", "home-beta"); err != nil || !adopted || s.Mirror().HomeID() != "home-beta" {
		t.Fatalf("Mirror().AdoptCopySource = (%v, %v, homeID=%q), want (true, nil, home-beta)", adopted, err, s.Mirror().HomeID())
	}
	if err := s.Mirror().DropCopyNotFrom("home-gamma"); err != nil {
		t.Fatalf("Mirror().DropCopyNotFrom failed while Home fenced: %v", err)
	}
	if s.Mirror().Active() || s.Mirror().HasSession("mir-fenced") || s.Mirror().HasRuntime("mir-fenced") || s.Mirror().CopiedSetting("theme", "home-beta") != "" {
		t.Fatalf("Mirror() retained stale state after DropCopyNotFrom: active=%v homeID=%q", s.Mirror().Active(), s.Mirror().HomeID())
	}
	if got := s.Get("home-own"); got == nil {
		t.Fatal("Mirror().DropCopyNotFrom removed Home session")
	}
	if wt := s.Machine().GetWorktree("/work/wt-fenced"); wt == nil || wt.Branch != "feat/fenced" {
		t.Fatalf("Mirror().DropCopyNotFrom affected Machine worktree: %+v", wt)
	}

	lift()
	if s.Home().Fenced() {
		t.Fatal("Home().Fenced() = true after lift()")
	}
	if err := s.Home().SetSettingChecked("theme", "light"); err != nil {
		t.Fatalf("Home().SetSettingChecked after lift(): %v", err)
	}
	if got := s.Home().GetSetting("theme"); got != "light" {
		t.Fatalf("Home().GetSetting(theme) = %q, want light", got)
	}
}
