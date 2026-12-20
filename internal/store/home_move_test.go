package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func TestHomeMovePreservesMachineTablesOutpostHomeIDAndEachMachinesProjectsDirectory(t *testing.T) {
	dir := t.TempDir()
	homeDB := filepath.Join(dir, "home.db")
	targetDB := filepath.Join(dir, "target.db")
	snapshot := filepath.Join(dir, "snapshot.db")
	movedHomeDB := filepath.Join(dir, "moved-home.db")
	movedOutpostDB := filepath.Join(dir, "moved-outpost.db")

	homeStore, err := NewWithDB(homeDB)
	if err != nil {
		t.Fatal(err)
	}
	homeID := homeStore.MachineID()
	profile, _ := mustCreateProfile(t, homeStore, "Work")

	targetStore, err := NewWithDB(targetDB)
	if err != nil {
		homeStore.Close()
		t.Fatal(err)
	}
	targetID := targetStore.MachineID()

	if _, err := homeStore.db.Exec(`INSERT INTO machines (id, name, transport, destination, added_at) VALUES (?, 'target', 'ssh', 'target-ssh', '2026-11-20T00:00:00Z')`, targetID); err != nil {
		t.Fatal(err)
	}
	if _, err := homeStore.db.Exec(`INSERT INTO adapter_terminals (terminal_id, owner) VALUES ('home-term', 'codex')`); err != nil {
		t.Fatal(err)
	}
	if _, err := homeStore.db.Exec(`INSERT INTO supervised_parks (child, parked_at) VALUES ('home-child', '2026-11-20T00:00:00Z')`); err != nil {
		t.Fatal(err)
	}
	if _, err := targetStore.db.Exec(`INSERT INTO adapter_terminals (terminal_id, owner) VALUES ('target-term', 'claude')`); err != nil {
		t.Fatal(err)
	}
	if _, err := targetStore.db.Exec(`INSERT INTO supervised_parks (child, parked_at) VALUES ('target-child', '2026-11-20T00:00:00Z')`); err != nil {
		t.Fatal(err)
	}

	homeStore.Add(&protocol.Session{ID: "home-live", Label: "home-live", Agent: "claude", Directory: "/work", ProfileID: profile.ID}, "home-live")
	if _, err := homeStore.db.Exec(`INSERT OR REPLACE INTO session_runtime (session_id, state, home_id) VALUES ('home-live', 'idle', '')`); err != nil {
		t.Fatal(err)
	}
	homeStore.SetSetting(setting.ProjectsDirectory.Key, "~/Notebook/projects")
	targetStore.SetSetting(setting.ProjectsDirectory.Key, "~/code")
	if err := homeStore.Snapshot(snapshot); err != nil {
		t.Fatal(err)
	}
	homeStore.Close()
	targetStore.Close()

	moved := MovedHome{
		Home:          homeID,
		Target:        targetID,
		HomeTransport: "ssh",
		HomeDial:      "old-home",
		HomeDir:       "/Users/alice",
		Remaps: []PathRemap{
			{From: "/Users/alice/Notebook", To: "/home/alice/Notebook", Profiles: []string{profile.ID}},
		},
	}
	if err := BuildMovedHome(context.Background(), moved, snapshot, targetDB, movedHomeDB, ""); err != nil {
		t.Fatalf("BuildMovedHome: %v", err)
	}
	if err := BuildMovedOutpost(context.Background(), snapshot, movedOutpostDB, "home-uuid", homeID); err != nil {
		t.Fatalf("BuildMovedOutpost: %v", err)
	}

	checkDB := func(path string) *sql.DB {
		t.Helper()
		db, err := sql.Open("sqlite3", "file:"+path+"?mode=ro")
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { db.Close() })
		return db
	}

	newHome := checkDB(movedHomeDB)
	var termID, parkChild, projDir string
	if err := newHome.QueryRow(`SELECT terminal_id FROM adapter_terminals WHERE terminal_id IN ('home-term', 'target-term')`).Scan(&termID); err != nil || termID != "target-term" {
		t.Errorf("new home adapter_terminals = %q, %v; want target-term", termID, err)
	}
	if err := newHome.QueryRow(`SELECT child FROM supervised_parks`).Scan(&parkChild); err != nil || parkChild != "target-child" {
		t.Errorf("new home supervised_parks = %q, %v; want target-child", parkChild, err)
	}
	if err := newHome.QueryRow(`SELECT value FROM settings WHERE key = ? AND copied_from = ''`, setting.ProjectsDirectory.Key).Scan(&projDir); err != nil || projDir != "~/code" {
		t.Errorf("new home projects_directory = %q, %v; want its own machine's ~/code", projDir, err)
	}

	oldOutpost := checkDB(movedOutpostDB)
	var outTerm, outPark, runtimeHomeID, outProjects string
	if err := oldOutpost.QueryRow(`SELECT terminal_id FROM adapter_terminals WHERE terminal_id IN ('home-term', 'target-term')`).Scan(&outTerm); err != nil || outTerm != "home-term" {
		t.Errorf("moved outpost adapter_terminals = %q, %v; want home-term", outTerm, err)
	}
	if err := oldOutpost.QueryRow(`SELECT child FROM supervised_parks`).Scan(&outPark); err != nil || outPark != "home-child" {
		t.Errorf("moved outpost supervised_parks = %q, %v; want home-child", outPark, err)
	}
	if err := oldOutpost.QueryRow(`SELECT home_id FROM session_runtime WHERE session_id = 'home-live'`).Scan(&runtimeHomeID); err != nil || runtimeHomeID != "home-uuid" {
		t.Errorf("moved outpost session_runtime.home_id = %q, %v; want home-uuid", runtimeHomeID, err)
	}
	if err := oldOutpost.QueryRow(`SELECT value FROM settings WHERE key = ? AND copied_from = ''`, setting.ProjectsDirectory.Key).Scan(&outProjects); err != nil || outProjects != "~/Notebook/projects" {
		t.Errorf("moved outpost projects_directory = %q, %v; want its own ~/Notebook/projects", outProjects, err)
	}
}

func TestKeepMovedSecretsFallsBackToDatabaseOnKeychainRefusalAndTimeout(t *testing.T) {
	setup := func(t *testing.T) (snapshot, targetDB, homeID, targetID string) {
		t.Helper()
		dir := t.TempDir()
		homeStore, err := NewWithDB(filepath.Join(dir, "home.db"))
		if err != nil {
			t.Fatal(err)
		}
		targetStore, err := NewWithDB(filepath.Join(dir, "target.db"))
		if err != nil {
			homeStore.Close()
			t.Fatal(err)
		}
		homeID, targetID = homeStore.MachineID(), targetStore.MachineID()
		if _, err := homeStore.db.Exec(`INSERT INTO machines (id, name, transport, destination, added_at) VALUES (?, 'target', 'ssh', 'target-ssh', '2026-11-20T00:00:00Z')`, targetID); err != nil {
			t.Fatal(err)
		}
		if _, err := homeStore.SetSecret(setting.BroutSecrets.Key, "ts-secret-value"); err != nil {
			t.Fatal(err)
		}
		snapshot = filepath.Join(dir, "snapshot.db")
		if err := homeStore.Snapshot(snapshot); err != nil {
			t.Fatal(err)
		}
		homeStore.Close()
		targetStore.Close()
		return snapshot, filepath.Join(dir, "target.db"), homeID, targetID
	}

	t.Run("refused keychain keeps secret in database and logs", func(t *testing.T) {
		kc := testworld.StartKeychain(t)
		t.Setenv(config.TestKeychainEnv, kc.URL)
		snapshot, targetDB, homeID, targetID := setup(t)
		kc.Refuse("keyring is locked")

		var logged []string
		out := filepath.Join(t.TempDir(), "out.db")
		moved := MovedHome{
			Home:          homeID,
			Target:        targetID,
			HomeTransport: "ssh",
			HomeDial:      "old",
			Logf:          func(format string, args ...any) { logged = append(logged, fmt.Sprintf(format, args...)) },
		}
		if err := BuildMovedHome(context.Background(), moved, snapshot, targetDB, out, "daemon-target"); err != nil {
			t.Fatalf("BuildMovedHome should fall back instead of failing boot: %v", err)
		}
		rebuilt, err := NewWithDB(out)
		if err != nil {
			t.Fatal(err)
		}
		defer rebuilt.Close()
		if got := rebuilt.GetSetting(setting.BroutSecrets.Key); got != setting.SecretInDatabase {
			t.Errorf("setting = %q, want %q", got, setting.SecretInDatabase)
		}
		if got, err := rebuilt.Secret(setting.BroutSecrets.Key); err != nil || got != "ts-secret-value" {
			t.Errorf("Secret() = %q, %v; want ts-secret-value", got, err)
		}
		if len(logged) == 0 || !strings.Contains(logged[0], "keyring is locked") {
			t.Errorf("logs = %v, want fallback log mentioning refusal", logged)
		}
	})

	t.Run("hanging keychain cancels into database fallback and deletes late write", func(t *testing.T) {
		kc := testworld.StartKeychain(t)
		t.Setenv(config.TestKeychainEnv, kc.URL)

		s, err := NewWithDB(filepath.Join(t.TempDir(), "moved.db"))
		if err != nil {
			t.Fatal(err)
		}
		defer s.Close()
		key := setting.BroutSecrets.Key
		if _, err := s.db.Exec(`INSERT INTO secrets (key, value) VALUES (?, ?)`, key, "ts-secret-value"); err != nil {
			t.Fatal(err)
		}
		if _, err := s.db.Exec(`INSERT OR REPLACE INTO settings (key, value, copied_from) VALUES (?, ?, '')`, key, setting.SecretInKeychain); err != nil {
			t.Fatal(err)
		}

		arrived := kc.NeverAnswerWrites()
		deleted := kc.NextDelete()
		ctx, cancel := context.WithCancel(context.Background())
		go func() {
			<-arrived
			cancel()
		}()

		tx, err := s.db.Begin()
		if err != nil {
			t.Fatal(err)
		}
		var logged []string
		err = keepMovedSecrets(ctx, tx, "daemon-target", func(format string, args ...any) {
			logged = append(logged, fmt.Sprintf(format, args...))
		})
		if err != nil {
			tx.Rollback()
			t.Fatalf("keepMovedSecrets should fall back on keychain timeout: %v", err)
		}
		if err := tx.Commit(); err != nil {
			t.Fatal(err)
		}
		s.mu.Lock()
		err = s.reloadSettingsLocked()
		s.mu.Unlock()
		if err != nil {
			t.Fatal(err)
		}
		if got := s.GetSetting(key); got != setting.SecretInDatabase {
			t.Errorf("setting = %q, want %q", got, setting.SecretInDatabase)
		}
		if got, err := s.Secret(key); err != nil || got != "ts-secret-value" {
			t.Errorf("Secret() = %q, %v; want ts-secret-value", got, err)
		}
		if len(logged) == 0 || !strings.Contains(logged[0], "timed out") {
			t.Errorf("logs = %v, want fallback log mentioning timeout", logged)
		}
		kc.AnswerWrites()
		<-deleted
		if items := kc.Items(); len(items) != 0 {
			t.Errorf("late keychain write was orphaned after timeout: %v", items)
		}
	})
}

func TestSetSecretChecksFenceBeforeKeychainAndRefusesOrphanOverwrite(t *testing.T) {
	kc := testworld.StartKeychain(t)
	t.Setenv(config.TestKeychainEnv, kc.URL)

	s, err := NewWithDB(filepath.Join(t.TempDir(), "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	s.KeepSecretsInKeychainOf("daemon-1")
	key := setting.BroutSecrets.Key

	shown, err := s.SetSecret(key, "initial-secret")
	if err != nil || shown != setting.SecretInKeychain {
		t.Fatalf("initial SetSecret = %q, %v", shown, err)
	}

	// Fencing must reject SetSecret BEFORE touching the keychain.
	lift := s.Fence()
	if _, err := s.SetSecret(key, "should-not-write"); !errors.Is(err, ErrFenced) {
		t.Fatalf("SetSecret while fenced = %v, want ErrFenced", err)
	}
	if _, err := s.SetSecret(key, ""); !errors.Is(err, ErrFenced) {
		t.Fatalf("clear SetSecret while fenced = %v, want ErrFenced", err)
	}
	if items := kc.Items(); items["attn/daemon-1/"+key] != "initial-secret" {
		t.Fatalf("keychain mutated while fenced: %v", items)
	}
	lift()

	// Removing the keychain while a secret is stored in it must refuse overwrite instead of silently orphaning.
	kc.Remove()
	if _, err := s.SetSecret(key, "replacement-secret"); err == nil {
		t.Fatalf("SetSecret overwrite when keychain disappeared succeeded, want error")
	}
	if got := s.GetSetting(key); got != setting.SecretInKeychain {
		t.Fatalf("setting after refused overwrite = %q, want %q", got, setting.SecretInKeychain)
	}

	// Closing the store makes Secret return an error cleanly instead of panicking on nil s.db.
	kc.Restore()
	if _, err := s.SetSecret(key, ""); err != nil {
		t.Fatal(err)
	}
	kc.Remove()
	if _, err := s.SetSecret(key, "db-secret"); err != nil {
		t.Fatal(err)
	}
	s.Close()
	if _, err := s.Secret(key); err == nil {
		t.Fatalf("Secret() on closed store succeeded, want error")
	}
}

func TestEverySchemaTableIsClassifiedForHomeMove(t *testing.T) {
	raw, err := os.ReadFile("schema.sql")
	if err != nil {
		t.Fatal(err)
	}
	sqlText := string(raw)
	if strings.Contains(strings.ToUpper(sqlText), "WITHOUT ROWID") {
		t.Fatalf("schema.sql declares a WITHOUT ROWID table; SQLite update hooks never fire for WITHOUT ROWID tables")
	}

	homeTables := map[string]bool{
		"analytics_builds":                  true,
		"analytics_outbox":                  true,
		"analytics_sequences":               true,
		"approval_rules":                    true,
		"artifact_versions":                 true,
		"artifacts":                         true,
		"ask_amendments":                    true,
		"ask_command_runs":                  true,
		"ask_drafts":                        true,
		"ask_references":                    true,
		"asks":                              true,
		"attachments":                       true,
		"attndoc_conversion_lru":            true,
		"attndoc_linked_copies":             true,
		"attndoc_sidecar":                   true,
		"attndoc_sidecar_ops":               true,
		"bots":                              true,
		"authors":                           true,
		"automation_continuity_bindings":    true,
		"automation_definitions":            true,
		"automation_guard_checks":           true,
		"automation_occurrences":            true,
		"automation_provider_cursors":       true,
		"automation_review_request_edges":   true,
		"automation_runs":                   true,
		"code_nav_setups":                   true,
		"command_usage":                     true,
		"crew_members":                      true,
		"delegation_operations":             true,
		"delegation_preference_revisions":   true,
		"desktop_panes":                     true,
		"desktops":                          true,
		"document_collections":              true,
		"file_activity":                     true,
		"garden_seed_artifact_observations": true,
		"garden_seed_event_receipts":        true,
		"garden_seed_event_sources":         true,
		"garden_seed_watches":               true,
		"github_hosts":                      true,
		"held_phone_pushes":                 true,
		"inbox_delivery":                    true,
		"inbox_doorbells":                   true,
		"inbox_items":                       true,
		"jobs":                              true,
		"kept_conversation_pins":            true,
		"kept_conversations":                true,
		"launch_desktops":                   true,
		"live_doc_ops":                      true,
		"live_docs":                         true,
		"markdown_annotation_drafts":        true,
		"model_calls":                       true,
		"module_command_runs":               true,
		"notebook_folders":                  true,
		"notice_runs":                       true,
		"notifications":                     true,
		"paired_senders":                    true,
		"peer_messages":                     true,
		"phone_pairings":                    true,
		"phone_push_bells":                  true,
		"pr_interactions":                   true,
		"profile_migration":                 true,
		"profile_settings":                  true,
		"profiles":                          true,
		"prs":                               true,
		"pull_request_watches":              true,
		"quick_captures":                    true,
		"recent_locations":                  true,
		"repos":                             true,
		"repository_choices":                true,
		"review_comments":                   true,
		"review_viewed_files":               true,
		"reviewer_sessions":                 true,
		"reviews":                           true,
		"schema_migrations":                 true,
		"secrets":                           true,
		"seed_waits":                        true,
		"sent_phone_pushes":                 true,
		"session_annotation_drafts":         true,
		"session_exit_screens":              true,
		"session_focus":                     true,
		"session_launches":                  true,
		"session_pull_requests":             true,
		"session_routings":                  true,
		"session_runtime":                   true,
		"session_teardown_tombstones":       true,
		"sessions":                          true,
		"settings":                          true,
		"tasks":                             true,
		"terminal_bindings":                 true,
		"terminal_open_commands":            true,
		"terminal_views":                    true,
		"update_requests":                   true,
		"update_run_outposts":               true,
		"update_runs":                       true,
		"vents":                             true,
		"view_drafts":                       true,
		"view_files":                        true,
		"view_sends":                        true,
		"view_started":                      true,
		"view_versions":                     true,
		"views":                             true,
	}

	tableRe := regexp.MustCompile(`(?m)^CREATE TABLE "?([A-Za-z0-9_]+)"?`)
	schemaTables := map[string]bool{}
	for _, match := range tableRe.FindAllStringSubmatch(sqlText, -1) {
		name := match[1]
		if strings.HasPrefix(name, "sqlite_") {
			continue
		}
		schemaTables[name] = true
	}

	machineSet := map[string]int{}
	for i, name := range machineTables {
		if !schemaTables[name] {
			t.Errorf("machineTables lists %q which is not in schema.sql", name)
		}
		if _, dup := machineSet[name]; dup {
			t.Errorf("machineTables lists %q more than once", name)
		}
		machineSet[name] = i
	}
	fenceSet := map[string]bool{}
	for _, name := range writesAFenceAllows {
		if !schemaTables[name] {
			t.Errorf("writesAFenceAllows lists %q which is not in schema.sql", name)
		}
		if _, both := machineSet[name]; both {
			t.Errorf("table %q is in both machineTables and writesAFenceAllows", name)
		}
		fenceSet[name] = true
	}
	for name := range homeTables {
		if !schemaTables[name] {
			t.Errorf("homeTables lists %q which is no longer in schema.sql", name)
		}
		if _, both := machineSet[name]; both {
			t.Errorf("table %q is in both homeTables and machineTables", name)
		}
		if fenceSet[name] {
			t.Errorf("table %q is in both homeTables and writesAFenceAllows", name)
		}
	}
	for name := range schemaTables {
		if _, ok := machineSet[name]; ok {
			continue
		}
		if fenceSet[name] || homeTables[name] {
			continue
		}
		t.Errorf("table %q in schema.sql is unclassified: add it to machineTables (if machine-local), writesAFenceAllows (if daemon bookkeeping), or homeTables in home_move_test.go", name)
	}

	s, err := NewWithDB(filepath.Join(t.TempDir(), "fk.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	for idx, table := range machineTables {
		rows, err := s.db.Query(`PRAGMA foreign_key_list(` + table + `)`)
		if err != nil {
			t.Fatal(err)
		}
		for rows.Next() {
			var id, seq int
			var parent, from, to, onUpdate, onDelete, match string
			if err := rows.Scan(&id, &seq, &parent, &from, &to, &onUpdate, &onDelete, &match); err != nil {
				rows.Close()
				t.Fatal(err)
			}
			if parentIdx, ok := machineSet[parent]; ok && parentIdx > idx {
				t.Errorf("machineTables places child %q (index %d) before parent %q (index %d)", table, idx, parent, parentIdx)
			}
		}
		rows.Close()
	}
}
