package store

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func TestHomeMovePreservesMachineTablesOutpostHomeIDAndEachMachinesProjectsDirectory(t *testing.T) {
	dir := t.TempDir()
	homeDir := filepath.Join(dir, "home")
	targetDir := filepath.Join(dir, "target")
	homeDB := filepath.Join(homeDir, "home.db")
	targetDB := filepath.Join(targetDir, "home.db")
	snapshot := filepath.Join(dir, "snapshot.db")
	movedHomeDB := filepath.Join(targetDir, "moved-home.db")
	movedOutpostMirror := filepath.Join(homeDir, "moved-mirror.db")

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

	if _, err := homeStore.home.db.Exec(`INSERT INTO machines (id, name, transport, destination, added_at) VALUES (?, 'target', 'ssh', 'target-ssh', '2026-11-20T00:00:00Z')`, targetID); err != nil {
		t.Fatal(err)
	}
	if err := homeStore.SaveAdapterTerminal("home-term", "codex"); err != nil {
		t.Fatal(err)
	}
	if err := homeStore.SaveSupervisedPark(SupervisedPark{Child: "home-child"}); err != nil {
		t.Fatal(err)
	}
	if err := targetStore.SaveAdapterTerminal("target-term", "claude"); err != nil {
		t.Fatal(err)
	}
	if err := targetStore.SaveSupervisedPark(SupervisedPark{Child: "target-child"}); err != nil {
		t.Fatal(err)
	}

	homeStore.Add(&protocol.Session{ID: "home-live", Label: "home-live", Agent: "claude", Directory: "/work", ProfileID: profile.ID}, "home-live")
	if _, err := homeStore.home.db.Exec(`INSERT OR REPLACE INTO session_runtime (session_id, state) VALUES ('home-live', 'idle')`); err != nil {
		t.Fatal(err)
	}
	homeStore.Add(&protocol.Session{ID: "target-live", Label: "target-live", Agent: "claude", Directory: "/target-work", ProfileID: profile.ID, Host: protocol.Ptr(targetID)}, "target-live")
	if err := targetStore.ApplyCopy(context.Background(), "home-uuid", []protocol.CopyRow{
		{Table: protocol.CopyTableSessions, Key: "target-live", Columns: protocol.RecordUnknown{"id": "target-live", "user_label": "target-live", "directory": "/target-work", "host": targetID, "profile_id": profile.ID}},
	}); err != nil {
		t.Fatal(err)
	}
	if !targetStore.SaveSessionRuntime("target-live", SessionRuntimeState{Live: true, State: protocol.SessionStateWorking}) {
		t.Fatal("save target mirror runtime failed")
	}
	homeStore.SetSetting(setting.ProjectsDirectory.Key, "~/Notebook/projects")
	homeStore.SetSetting("theme", "dark")
	targetStore.SetSetting(setting.ProjectsDirectory.Key, "~/code")
	made, err := homeStore.ForProfile(profile.ID).UpsertAutomationDefinition(0, "Site", `{"name":"Site","prompt":"Build.","location":{"path":"/Users/alice/Notebook/projects/site"}}`, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := homeStore.ForProfile(profile.ID).UpsertAutomationDefinition(made.ID, "Site", `{"name":"Site","prompt":"Build.","location":{"path":"/srv/site"}}`, time.Now()); err != nil {
		t.Fatal(err)
	}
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
	if err := BuildMovedHome(context.Background(), moved, snapshot, targetDB, MirrorDBPath(targetDB), movedHomeDB, ""); err != nil {
		t.Fatalf("BuildMovedHome: %v", err)
	}
	if err := BuildMovedOutpost(context.Background(), snapshot, movedOutpostMirror, "home-uuid", homeID); err != nil {
		t.Fatalf("BuildMovedOutpost: %v", err)
	}

	if err := os.Rename(movedHomeDB, targetDB); err != nil {
		t.Fatal(err)
	}
	_ = os.Remove(MirrorDBPath(targetDB))
	reopenedTarget, err := NewWithDB(targetDB)
	if err != nil {
		t.Fatal(err)
	}
	defer reopenedTarget.Close()
	if versions, err := reopenedTarget.ListAutomationVersions(made.ID); err != nil || len(versions) != 2 ||
		!strings.Contains(versions[0].SpecJSON, `"/srv/site"`) || !strings.Contains(versions[1].SpecJSON, `"/home/alice/Notebook/projects/site"`) {
		t.Errorf("the moved automation keeps versions %+v (%v), want the earlier one to follow the Notebook", versions, err)
	}
	if owner, ok, err := reopenedTarget.AdapterTerminalOwner("target-term"); err != nil || !ok || owner != "claude" {
		t.Errorf("new home adapter_terminals target-term = %q, %v, %v; want claude", owner, ok, err)
	}
	if _, ok, err := reopenedTarget.AdapterTerminalOwner("home-term"); err != nil || ok {
		t.Errorf("new home leaked home-term: ok=%v err=%v", ok, err)
	}
	if _, ok, err := reopenedTarget.GetSupervisedPark("target-child"); err != nil || !ok {
		t.Errorf("new home supervised_parks target-child missing: ok=%v err=%v", ok, err)
	}
	if got := reopenedTarget.GetSetting(setting.ProjectsDirectory.Key); got != "~/code" {
		t.Errorf("new home projects_directory = %q; want its own machine's ~/code", got)
	}
	if got := reopenedTarget.GetSetting("theme"); got != "dark" {
		t.Errorf("new home theme = %q; want home's dark", got)
	}
	if rt := reopenedTarget.Get("target-live"); rt == nil || rt.State != protocol.SessionStateWorking {
		t.Errorf("new home did not carry target's mirrored session_runtime: %+v", rt)
	}

	_ = os.Remove(homeDB)
	if err := os.Rename(movedOutpostMirror, MirrorDBPath(homeDB)); err != nil {
		t.Fatal(err)
	}
	reopenedHomeAsOutpost, err := NewWithDB(homeDB)
	if err != nil {
		t.Fatal(err)
	}
	defer reopenedHomeAsOutpost.Close()
	if reopenedHomeAsOutpost.MachineID() != homeID {
		t.Errorf("old home machine id changed %q -> %q", homeID, reopenedHomeAsOutpost.MachineID())
	}
	if owner, ok, err := reopenedHomeAsOutpost.AdapterTerminalOwner("home-term"); err != nil || !ok || owner != "codex" {
		t.Errorf("moved outpost adapter_terminals home-term = %q, %v, %v; want codex", owner, ok, err)
	}
	if _, ok, err := reopenedHomeAsOutpost.GetSupervisedPark("home-child"); err != nil || !ok {
		t.Errorf("moved outpost supervised_parks home-child missing: ok=%v err=%v", ok, err)
	}
	if got := reopenedHomeAsOutpost.SessionRuntimeRecords("home-live").HomeID; got != "home-uuid" {
		t.Errorf("moved outpost session_runtime HomeID = %q; want home-uuid", got)
	}
	if got := reopenedHomeAsOutpost.GetSetting(setting.ProjectsDirectory.Key); got != "~/Notebook/projects" {
		t.Errorf("moved outpost projects_directory = %q; want its own ~/Notebook/projects", got)
	}
	if got := reopenedHomeAsOutpost.CopiedSetting("theme", "home-uuid"); got != "dark" {
		t.Errorf("moved outpost copied theme = %q; want dark", got)
	}
}

func TestKeepMovedSecretsFallsBackToDatabaseOnKeychainRefusalAndTimeout(t *testing.T) {
	setup := func(t *testing.T) (snapshot, targetDB, targetMirror, homeID, targetID string) {
		t.Helper()
		dir := t.TempDir()
		homeStore, err := NewWithDB(filepath.Join(dir, "home", "home.db"))
		if err != nil {
			t.Fatal(err)
		}
		targetDB = filepath.Join(dir, "target", "home.db")
		targetStore, err := NewWithDB(targetDB)
		if err != nil {
			homeStore.Close()
			t.Fatal(err)
		}
		homeID, targetID = homeStore.MachineID(), targetStore.MachineID()
		if _, err := homeStore.home.db.Exec(`INSERT INTO machines (id, name, transport, destination, added_at) VALUES (?, 'target', 'ssh', 'target-ssh', '2026-11-20T00:00:00Z')`, targetID); err != nil {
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
		return snapshot, targetDB, MirrorDBPath(targetDB), homeID, targetID
	}

	t.Run("refused keychain keeps secret in database and logs", func(t *testing.T) {
		kc := testworld.StartKeychain(t)
		t.Setenv(config.TestKeychainEnv, kc.URL)
		snapshot, targetDB, targetMirror, homeID, targetID := setup(t)
		kc.Refuse("keyring is locked")

		var logged []string
		out := filepath.Join(t.TempDir(), "home.db")
		moved := MovedHome{
			Home:          homeID,
			Target:        targetID,
			HomeTransport: "ssh",
			HomeDial:      "old",
			Logf:          func(format string, args ...any) { logged = append(logged, fmt.Sprintf(format, args...)) },
		}
		if err := BuildMovedHome(context.Background(), moved, snapshot, targetDB, targetMirror, out, "daemon-target"); err != nil {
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
		if _, err := s.home.db.Exec(`INSERT INTO secrets (key, value) VALUES (?, ?)`, key, "ts-secret-value"); err != nil {
			t.Fatal(err)
		}
		if _, err := s.home.db.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, key, setting.SecretInKeychain); err != nil {
			t.Fatal(err)
		}

		arrived := kc.NeverAnswerWrites()
		deleted := kc.NextDelete()
		ctx, cancel := context.WithCancel(context.Background())
		go func() {
			<-arrived
			cancel()
		}()

		tx, err := s.home.db.Begin()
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
		"attndoc_sidecar":                   true,
		"attndoc_sidecar_ops":               true,
		"bot_versions":                      true,
		"bots":                              true,
		"authors":                           true,
		"automation_continuity_bindings":    true,
		"automation_definition_versions":    true,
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

	for _, name := range legacyMachineTables {
		if schemaTables[name] {
			t.Errorf("machine-local table %q must live in machine.db, not home.db schema.sql", name)
		}
	}
	fenceSet := map[string]bool{}
	for _, name := range writesAFenceAllows {
		if !schemaTables[name] {
			t.Errorf("writesAFenceAllows lists %q which is not in schema.sql", name)
		}
		fenceSet[name] = true
	}
	for name := range homeTables {
		if !schemaTables[name] {
			t.Errorf("homeTables lists %q which is no longer in schema.sql", name)
		}
		if fenceSet[name] {
			t.Errorf("table %q is in both homeTables and writesAFenceAllows", name)
		}
	}
	for name := range schemaTables {
		if fenceSet[name] || homeTables[name] {
			continue
		}
		t.Errorf("table %q in schema.sql is unclassified: add it to writesAFenceAllows (if daemon bookkeeping) or homeTables in home_move_test.go", name)
	}
}
