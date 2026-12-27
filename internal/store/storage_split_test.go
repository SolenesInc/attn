package store

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/setting"
)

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
		t.Fatalf("open machine.db: %v", err)
	}
	if _, err := db.Exec(`INSERT INTO machine_settings (key, value) VALUES ('k', 'v1')`); err != nil {
		db.Close()
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	next := machineMigrations[len(machineMigrations)-1].version + 1
	withNext := append(append([]auxMigration(nil), machineMigrations...), auxMigration{
		version: next,
		desc:    "add test marker column",
		sql:     `CREATE TABLE machine_next_marker (id INTEGER PRIMARY KEY); INSERT INTO machine_next_marker (id) VALUES (1);`,
	})
	db2, err := openMachineDBWithMigrations(machinePath, withNext)
	if err != nil {
		t.Fatalf("upgrade machine.db to v%d: %v", next, err)
	}
	var marker int
	if err := db2.QueryRow(`SELECT COUNT(*) FROM machine_next_marker`).Scan(&marker); err != nil || marker != 1 {
		db2.Close()
		t.Fatalf("machine.db v%d migration did not run: count=%d err=%v", next, marker, err)
	}
	var val string
	if err := db2.QueryRow(`SELECT value FROM machine_settings WHERE key = 'k'`).Scan(&val); err != nil || val != "v1" {
		db2.Close()
		t.Fatalf("machine.db data lost across upgrade: val=%q err=%v", val, err)
	}
	if err := db2.Close(); err != nil {
		t.Fatal(err)
	}

	if _, err := openMachineDB(machinePath); err == nil || !errors.Is(err, errAuxSchemaUnsupported) || !strings.Contains(err.Error(), fmt.Sprint(next)) {
		t.Fatalf("openMachineDB on future v%d = %v, want it refused as unsupported", next, err)
	}
	homePath := filepath.Join(dir, HomeDBFileName)
	if err := CheckSchema(homePath); err == nil || !errors.Is(err, errAuxSchemaUnsupported) || !strings.Contains(err.Error(), fmt.Sprint(next)) {
		t.Fatalf("CheckSchema on future v%d machine.db = %v, want it refused as unsupported", next, err)
	}
}
