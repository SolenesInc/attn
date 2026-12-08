package chatlog_test

import (
	"database/sql"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
)

func TestOpenRefusesALogANewerBuildMigrated(t *testing.T) {
	path := filepath.Join(t.TempDir(), "chatlog.db")
	log, err := chatlog.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := log.Close(); err != nil {
		t.Fatal(err)
	}
	if log, err = chatlog.Open(path); err != nil {
		t.Fatalf("reopening a log this build migrated: %v", err)
	}
	if err := log.Close(); err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO schema_migrations (version) VALUES (9007199254740991)`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := chatlog.Open(path); err == nil || !strings.Contains(err.Error(), "9007199254740991") {
		t.Fatalf("opened a log holding a migration this build does not know: %v", err)
	}
}
