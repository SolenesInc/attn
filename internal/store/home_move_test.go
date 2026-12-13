package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"path/filepath"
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
