package store

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

const rustSQLiteSettings = "../../rust/attn-rt/testdata/sqlite.json"

// The settings a connection reads back, which the Rust base must open SQLite with too.
var sqliteSettings = []string{
	"analysis_limit", "auto_vacuum", "automatic_index", "busy_timeout", "cache_size", "cache_spill", "cell_size_check",
	"checkpoint_fullfsync", "count_changes", "defer_foreign_keys", "empty_result_callbacks", "encoding", "foreign_keys",
	"full_column_names", "fullfsync", "hard_heap_limit", "ignore_check_constraints", "journal_mode", "journal_size_limit",
	"legacy_alter_table", "locking_mode", "max_page_count", "mmap_size", "page_size", "query_only", "recursive_triggers",
	"reverse_unordered_selects", "secure_delete", "short_column_names", "soft_heap_limit", "synchronous", "temp_store",
	"threads", "trusted_schema", "wal_autocheckpoint",
}

// TestTheRustBaseIsToldHowGoOpensSQLite fails when the file the Rust base checks itself against no longer says how
// this driver opens a database. ATTN_UPDATE_TESTDATA=1 writes it.
func TestTheRustBaseIsToldHowGoOpensSQLite(t *testing.T) {
	db, _ := connectSQLite(filepath.Join(t.TempDir(), "home.db"))
	defer db.Close()
	conn, err := db.Conn(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	read := map[string]string{}
	for _, setting := range sqliteSettings {
		var value string
		if err := conn.QueryRowContext(t.Context(), "PRAGMA "+setting).Scan(&value); err != nil {
			t.Fatalf("PRAGMA %s: %v", setting, err)
		}
		read[setting] = value
	}
	want, err := json.MarshalIndent(read, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	want = append(want, '\n')
	if os.Getenv("ATTN_UPDATE_TESTDATA") == "1" {
		if err := os.WriteFile(rustSQLiteSettings, want, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	got, err := os.ReadFile(rustSQLiteSettings)
	if err != nil {
		t.Fatal(err)
	}
	if string(got) != string(want) {
		t.Fatalf("%s says\n%s\nGo's driver opens a database with\n%s\nrun this test with ATTN_UPDATE_TESTDATA=1", rustSQLiteSettings, got, want)
	}
}
