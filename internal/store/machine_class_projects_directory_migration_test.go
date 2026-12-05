package store

import (
	"context"
	"database/sql"
	"path/filepath"
	"testing"
)

func TestAnUpgradedDatabaseDropsTheHomesCopyOfTheProjectsDirectory(t *testing.T) {
	const version = 1796493663407983
	path := filepath.Join(t.TempDir(), "outpost.db")
	db, err := OpenDBAtSchemaVersion(path, version-1)
	if err != nil {
		t.Fatal(err)
	}
	err = transactWritingCopies(context.Background(), db, func(tx *sql.Tx) error {
		for _, key := range []string{"projects_directory", "theme"} {
			if _, err := tx.Exec(`INSERT INTO settings(key,value,copied_from) VALUES(?,'the home''s','d-home')`, key); err != nil {
				return err
			}
			if _, err := tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) VALUES('laptop','settings',?)`, key); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	var copied, queued int
	if err := s.db.QueryRow(`SELECT (SELECT COUNT(*) FROM settings WHERE key = 'projects_directory'), (SELECT COUNT(*) FROM outpost_outbox WHERE tbl = 'settings' AND key = 'projects_directory')`).Scan(&copied, &queued); err != nil || copied != 0 || queued != 0 {
		t.Fatalf("projects_directory after the upgrade: %d copied rows and %d queued copies, %v; want neither", copied, queued, err)
	}
	if err := s.SetSettingChecked("projects_directory", "~/code"); err != nil {
		t.Fatalf("setting this machine's own projects_directory after the upgrade: %v", err)
	}
	if s.CopiedSetting("theme", "d-home") != "the home's" {
		t.Fatal("the upgrade dropped a copied home setting")
	}
}
