package daemon_test

import (
	"database/sql"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/testworld"

	_ "github.com/mattn/go-sqlite3"
)

const (
	backupRotationKeep     = 12
	backupPremigrationKeep = 5
)

func TestTheDaemonBacksUpOnStartKeepingTheNewestRotationAndPreMigrationSnapshots(t *testing.T) {
	t.Setenv("ATTN_INSTANCE", "backups")
	var backups string
	var rotating, premigration []string
	preparedBackupUpgrade(t, func(dir string) {
		backups = filepath.Join(dir, "backups")
		for day := 1; day <= backupRotationKeep; day++ {
			rotating = append(rotating, plantBackup(t, backups, fmt.Sprintf("attn-199912%02d-000000.db", day)))
			if day == 2 {
				rotating = append(rotating, plantBackup(t, backups, "attn-19991202-000000-2.db"))
			}
		}
		for day := 1; day <= backupPremigrationKeep+2; day++ {
			premigration = append(premigration, plantBackup(t, backups, fmt.Sprintf("attn-premigration-9-199912%02d-000000.db", day)))
		}
	}, func(t *testing.T, w *world) {
		w.advance(0)
		taken := backupsNamed(t, backups, "attn-2000")
		if len(taken) != 1 {
			t.Fatalf("after starting, the daemon has taken backups %v, want one", taken)
		}
		assertUsableDatabase(t, filepath.Join(backups, taken[0]))
		assertMode(t, backups, 0o700)
		assertMode(t, filepath.Join(backups, taken[0]), 0o600)
		assertMode(t, filepath.Join(w.Dir, "attn.db"), 0o600)
		if got := backupsNamed(t, backups, "attn-1999"); !slices.Equal(got, slices.Sorted(slices.Values(rotating[2:]))) {
			t.Errorf("the rotation kept %v, want the %d newest older backups %v beside the one taken", got, backupRotationKeep-1, rotating[2:])
		}
		if got := backupsNamed(t, backups, "attn-premigration-"); !slices.Equal(got, premigration[2:]) {
			t.Errorf("the pre-migration snapshots kept are %v, want the %d newest %v", got, backupPremigrationKeep, premigration[2:])
		}
	})
}

func TestTheDaemonBacksUpInADataDirectoryWhosePathHoldsURICharacters(t *testing.T) {
	prepared := setWorldEnv(t, testworld.PrepareInDataDirNamed(t, "my data #1?100%25", ""))
	preparedBackupStart(t, prepared, func(t *testing.T, w *world) {
		w.advance(0)
		backups := filepath.Join(prepared.Dir, "backups")
		taken := backupsNamed(t, backups, "attn-2000")
		if len(taken) != 1 {
			t.Fatalf("after starting in %s, the daemon has taken backups %v, want one", prepared.Dir, taken)
		}
		assertUsableDatabase(t, filepath.Join(backups, taken[0]))
	})
}

func plantBackup(t *testing.T, dir, name string) string {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, name), []byte("an older snapshot"), 0o644); err != nil {
		t.Fatal(err)
	}
	return name
}

func backupsNamed(t *testing.T, dir, prefix string) []string {
	t.Helper()
	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), prefix) && strings.HasSuffix(entry.Name(), ".db") {
			names = append(names, entry.Name())
		}
	}
	return names
}

func assertMode(t *testing.T, path string, want os.FileMode) {
	t.Helper()
	info, err := os.Stat(path)
	if err != nil {
		t.Fatalf("stat %s: %v", path, err)
	}
	if got := info.Mode().Perm(); got != want {
		t.Errorf("%s mode = %04o, want %04o", path, got, want)
	}
}

func assertUsableDatabase(t *testing.T, path string) {
	t.Helper()
	db, err := sql.Open("sqlite3", (&url.URL{Scheme: "file", Path: path, RawQuery: "mode=ro"}).String())
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var check string
	var tables int
	if err := db.QueryRow(`PRAGMA integrity_check`).Scan(&check); err != nil || check != "ok" {
		t.Errorf("the backup %s does not open as a sound database: %q, %v", path, check, err)
	}
	if err := db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'`).Scan(&tables); err != nil || tables == 0 {
		t.Errorf("the backup %s holds %d tables (%v), want the daemon's database", path, tables, err)
	}
}
func preparedBackupUpgrade(t *testing.T, before func(dir string), script func(t *testing.T, w *world)) {
	t.Helper()
	prepared := prepareWorld(t)
	before(prepared.Dir)
	preparedBackupStart(t, prepared, script)
}

func preparedBackupStart(t *testing.T, prepared *testworld.World, script func(t *testing.T, w *world)) {
	t.Helper()
	synctest.Test(t, func(t *testing.T) {
		bubbled := *prepared
		bubbled.T = t
		w := &world{World: &bubbled, bubbled: true}
		w.start()
		w.finishStartupWork()
		script(t, w)
	})
}
