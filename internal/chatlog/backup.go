package chatlog

import (
	"context"
	"database/sql"
	"net/url"
	"os"
	"path/filepath"
)

// FileName is the chat log's file, beside attn.db.
const FileName = "chatlog.db"

const unfinishedBackupName = "unfinished-chatlog-backup"

// BackupTo writes a consistent copy of the log to path, which appears whole or not at all.
func (l *Log) BackupTo(ctx context.Context, path string) error {
	return vacuumInto(ctx, l.read, path)
}

// Snapshot writes a consistent copy of the chat log file at from to path, which appears whole or not at all. It reads
// from as it stands, commits still in its write-ahead log included, and never writes to it, so call it only while no
// Log has the file open.
func Snapshot(ctx context.Context, from, path string) error {
	db, err := sql.Open("sqlite3", (&url.URL{Scheme: "file", Path: from, RawQuery: "mode=ro"}).String())
	if err != nil {
		return err
	}
	defer db.Close()
	return vacuumInto(ctx, db, path)
}

func vacuumInto(ctx context.Context, db *sql.DB, path string) error {
	unfinished := filepath.Join(filepath.Dir(path), unfinishedBackupName)
	_ = os.Remove(unfinished)
	if _, err := db.ExecContext(ctx, "VACUUM INTO ?", unfinished); err != nil {
		_ = os.Remove(unfinished)
		return err
	}
	if err := os.Chmod(unfinished, 0o600); err != nil {
		_ = os.Remove(unfinished)
		return err
	}
	return os.Rename(unfinished, path)
}
