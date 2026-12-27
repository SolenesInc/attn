package store

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"

	"github.com/mattn/go-sqlite3"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	backupNameLayout = "20060102-150405"
	backupNameSuffix = ".db"
)

const premigrationNamePrefix = "attn-premigration-"

const allRemainingPages = -1

func copyDatabase(destination, source *sqlite3.SQLiteConn) error {
	backup, err := destination.Backup("main", source, "main")
	if err != nil {
		return err
	}
	if _, err := backup.Step(allRemainingPages); err != nil {
		backup.Finish()
		return err
	}
	return backup.Finish()
}

func backupPreMigration(db *sql.DB, dbPath string, version int) (string, error) {
	dir := filepath.Join(filepath.Dir(dbPath), "backups")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", fmt.Errorf("create dir %s: %w", dir, err)
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		return "", fmt.Errorf("chmod dir %s: %w", dir, err)
	}

	stamp := stepclock.Process().Wall().UTC().Format(backupNameLayout)
	target := filepath.Join(dir, fmt.Sprintf("%s%d-%s%s", premigrationNamePrefix, version, stamp, backupNameSuffix))
	for attempt := 2; ; attempt++ {
		_, err := os.Stat(target)
		if os.IsNotExist(err) {
			break
		}
		if err != nil {
			return "", fmt.Errorf("stat target %s: %w", target, err)
		}
		target = filepath.Join(dir, fmt.Sprintf("%s%d.%d-%s%s", premigrationNamePrefix, version, attempt, stamp, backupNameSuffix))
	}

	if _, err := db.Exec("VACUUM INTO ?", target); err != nil {
		return "", fmt.Errorf("vacuum into %s: %w", target, err)
	}
	if err := os.Chmod(target, 0o600); err != nil {
		_ = os.Remove(target)
		return "", fmt.Errorf("chmod %s: %w", target, err)
	}

	return target, nil
}
