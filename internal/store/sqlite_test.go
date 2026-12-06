package store

import (
	"database/sql"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/garden"
)

func TestMigration148PreservesPendingGardenMailboxReceiptsAndNamesItsBell(t *testing.T) {
	path := filepath.Join(t.TempDir(), "migration-148.db")
	db, err := OpenDB(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`
		DROP TABLE garden_seed_event_receipts;
		DROP TABLE garden_seed_event_sources;
		DROP TABLE garden_seed_artifact_observations;
		CREATE TABLE agent_mailbox_items(id TEXT PRIMARY KEY, recipient_session_id TEXT,kind TEXT,source_id TEXT,coalesce_key TEXT,hint TEXT,prompt TEXT,created_at TEXT,notified_at TEXT,read_at TEXT);
		INSERT INTO agent_mailbox_items
			(id, recipient_session_id, kind, source_id, coalesce_key, hint, prompt, created_at, notified_at, read_at)
		VALUES
			('pending', 'sess-a', 'garden_seed', 's-one', 's-one', 'unblocked', '', '2026-09-12T12:00:00Z', '2026-09-12T12:01:00Z', ''),
			('read', 'sess-a', 'garden_seed', 's-two', 's-two', 'lifecycle', '', '2026-09-12T12:00:00Z', '2026-09-12T12:01:00Z', '2026-09-12T12:02:00Z')
	`); err != nil {
		db.Close()
		t.Fatal(err)
	}
	tx, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	if err := applyMigration148(tx); err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var hint, bell, notified, read string
	if err := db.QueryRow(`SELECT hint,bell_name,notified_at,read_at FROM agent_mailbox_items WHERE id='pending'`).Scan(&hint, &bell, &notified, &read); err != nil {
		t.Fatal(err)
	}
	if hint != "unblocked" || bell != "seed activity" || notified != "2026-09-12T12:01:00Z" || read != "" {
		t.Fatalf("pending row after migration = hint=%q bell=%q notified=%q read=%q", hint, bell, notified, read)
	}
	if err := db.QueryRow(`SELECT hint,bell_name,notified_at,read_at FROM agent_mailbox_items WHERE id='read'`).Scan(&hint, &bell, &notified, &read); err != nil {
		t.Fatal(err)
	}
	if hint != "lifecycle" || bell != "" || notified != "2026-09-12T12:01:00Z" || read != "2026-09-12T12:02:00Z" {
		t.Fatalf("read row after migration = hint=%q bell=%q notified=%q read=%q", hint, bell, notified, read)
	}
	for _, table := range []string{"garden_seed_event_receipts", "garden_seed_event_sources", "garden_seed_artifact_observations"} {
		var count int
		if err := db.QueryRow(`SELECT COUNT(*) FROM ` + table).Scan(&count); err != nil {
			t.Fatalf("%s missing after migration: %v", table, err)
		}
	}
}

func TestMigration79_ConvertsRecoverableFlagToState(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "migration-79.db")
	db, err := openDBAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("OpenDB setup: %v", err)
	}

	if _, err := db.Exec(`
		INSERT INTO sessions (id, label, directory, state, state_since, state_updated_at, last_seen)
		VALUES ('recoverable-session', 'Recoverable', '/tmp/recoverable', 'idle', '2026-07-24T00:00:00Z', '2026-07-24T00:00:00Z', '2026-07-24T00:00:00Z');
		ALTER TABLE sessions ADD COLUMN recoverable INTEGER NOT NULL DEFAULT 0;
		UPDATE sessions SET recoverable = 1 WHERE id = 'recoverable-session';
		DELETE FROM schema_migrations WHERE version >= 79;
	`); err != nil {
		t.Fatalf("seed pre-79 database: %v", err)
	}
	if err := db.Close(); err != nil {
		t.Fatalf("close pre-79 database: %v", err)
	}

	migrated, err := openDBAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("OpenDB migrate: %v", err)
	}
	defer migrated.Close()

	var state string
	if err := migrated.QueryRow(`SELECT state FROM sessions WHERE id = 'recoverable-session'`).Scan(&state); err != nil {
		t.Fatalf("read migrated session: %v", err)
	}
	if state != "recoverable" {
		t.Fatalf("state = %q, want recoverable", state)
	}

	if _, err := migrated.Exec(`SELECT recoverable FROM sessions LIMIT 1`); err == nil {
		t.Fatal("recoverable column still exists after migration")
	}
	if _, err := migrated.Exec(`DELETE FROM schema_migrations WHERE version >= 79`); err != nil {
		t.Fatalf("rewind migration 79 after column drop: %v", err)
	}
	if err := migrated.Close(); err != nil {
		t.Fatalf("close migrated database: %v", err)
	}
	migrated, err = openDBAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("rerun migration 79 without column: %v", err)
	}
	if err := migrated.Close(); err != nil {
		t.Fatalf("close reopened database: %v", err)
	}
}

func TestMigration134DropsTheWorkspaceContextAndKeeperState(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "test.db")
	s, err := newStoreAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("NewWithDB error: %v", err)
	}
	defer s.Close()

	statements := []string{
		`CREATE TABLE workspace_contexts (workspace_id TEXT PRIMARY KEY, content TEXT NOT NULL)`,
		`CREATE TABLE workspace_keeper_compact_backups (workspace_id TEXT PRIMARY KEY, source_content TEXT NOT NULL)`,
		`INSERT INTO workspace_contexts (workspace_id, content) VALUES ('workspace-1', '# Workspace Context')`,
		`INSERT INTO settings (key, value) VALUES ('workspace_keeper_compact', '{"agent":"claude","model":"haiku"}'), ('notebook.summarize_session.enabled', 'false'), ('notebook.cron.frequency', '0 3 * * *'), ('notebook.root', '/tmp/notebook')`,
		`INSERT INTO jobs (id, kind, unique_key, state, scheduled_at, created_at, updated_at) VALUES ('job-1', 'summarize_session', 'session-1', 'queued', '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z'), ('job-2', 'compact_context', 'workspace-1', 'queued', '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z'), ('job-3', 'session_title', 'session-1', 'queued', '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z')`,
		`INSERT INTO tasks (id, kind, subject, state, attempts, next_attempt_at, last_error, meta_json, requeued, created_at, updated_at) VALUES ('summarize_session:s-2', 'summarize_session', 's-2', 'queued', 1, '2026-09-05T00:00:00Z', '', '{}', 0, '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z'), ('reconcile:t-2', 'reconcile', 't-2', 'queued', 1, '2026-09-05T00:00:00Z', '', '{}', 0, '2026-09-05T00:00:00Z', '2026-09-05T00:00:00Z')`,
		`DELETE FROM schema_migrations WHERE version >= 134`,
	}
	for _, stmt := range statements {
		if _, err := s.db.Exec(stmt); err != nil {
			t.Fatalf("%s: %v", stmt, err)
		}
	}

	if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
		t.Fatalf("migrateDB error: %v", err)
	}

	for _, table := range []string{"workspace_contexts", "workspace_keeper_compact_backups"} {
		if tableExistsForTest(t, s.db, table) {
			t.Fatalf("%s still present after migration 134", table)
		}
	}
	var settings int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM settings WHERE key IN ('workspace_keeper_compact', 'notebook.summarize_session.enabled', 'notebook.cron.frequency')`).Scan(&settings); err != nil {
		t.Fatalf("count keeper settings: %v", err)
	}
	if settings != 0 {
		t.Fatalf("keeper settings remaining = %d, want 0", settings)
	}
	var notebookRoot string
	if err := s.db.QueryRow(`SELECT value FROM settings WHERE key = 'notebook.root'`).Scan(&notebookRoot); err != nil {
		t.Fatalf("read notebook.root: %v", err)
	}
	if notebookRoot != "/tmp/notebook" {
		t.Fatalf("notebook.root = %q, want it untouched", notebookRoot)
	}
	var kinds []string
	rows, err := s.db.Query(`SELECT kind FROM jobs ORDER BY id`)
	if err != nil {
		t.Fatalf("list jobs: %v", err)
	}
	defer rows.Close()
	for rows.Next() {
		var kind string
		if err := rows.Scan(&kind); err != nil {
			t.Fatalf("scan job: %v", err)
		}
		kinds = append(kinds, kind)
	}
	if len(kinds) != 1 || kinds[0] != "session_title" {
		t.Fatalf("jobs after migration = %v, want only session_title", kinds)
	}

}

func tableExistsForTest(t *testing.T, db *sql.DB, name string) bool {
	t.Helper()
	var got string
	err := db.QueryRow(`SELECT name FROM sqlite_master WHERE type='table' AND name=?`, name).Scan(&got)
	if err == sql.ErrNoRows {
		return false
	}
	if err != nil {
		t.Fatalf("tableExists(%s): %v", name, err)
	}
	return got == name
}

func TestMigration121BackfillsTheRequestClockAndIsRewindSafe(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "test.db")
	s, err := newStoreAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("NewWithDB: %v", err)
	}
	defer s.Close()

	observed := "2026-08-23T10:15:00Z"
	if _, err := s.db.Exec(`INSERT INTO sessions (id, label, directory, state, state_since, state_updated_at, last_seen) VALUES ('legacy-session', 'Legacy', '/tmp/legacy', 'waiting_input', ?, ?, ?)`, observed, observed, observed); err != nil {
		t.Fatal(err)
	}
	if _, err := s.db.Exec(`UPDATE sessions SET last_model_request_at = NULL WHERE id = 'legacy-session'`); err != nil {
		t.Fatalf("clear request clock: %v", err)
	}

	if _, err := s.db.Exec(`DELETE FROM schema_migrations WHERE version >= 121`); err != nil {
		t.Fatalf("rewind through migration 121: %v", err)
	}

	if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
		t.Fatalf("first migrateDB: %v", err)
	}
	if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
		t.Fatalf("second migrateDB: %v", err)
	}
	var requestAt string
	if err := s.db.QueryRow(`SELECT last_model_request_at FROM sessions WHERE id = 'legacy-session'`).Scan(&requestAt); err != nil {
		t.Fatalf("read request clock: %v", err)
	}
	if requestAt != observed {
		t.Fatalf("last_model_request_at = %q, want state observation %q", requestAt, observed)
	}
}

func TestMigration123AddsTranscriptPathAndIsRewindSafe(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "test.db")
	s, err := newStoreAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("NewWithDB: %v", err)
	}
	defer s.Close()

	if _, err := s.db.Exec(`INSERT INTO sessions (id, label, directory, agent, state_since, state_updated_at, last_seen) VALUES ('legacy-session', 'Legacy', '/tmp/legacy', 'codex', '', '', '')`); err != nil {
		t.Fatal(err)
	}
	s.SetResumeSessionID("legacy-session", "native-legacy")

	if _, err := s.db.Exec(`
		ALTER TABLE sessions DROP COLUMN transcript_path;
		DELETE FROM schema_migrations WHERE version >= 123;
	`); err != nil {
		t.Fatalf("rewind migration 123: %v", err)
	}

	if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
		t.Fatalf("first migrateDB: %v", err)
	}

	if _, err := s.db.Exec(`DELETE FROM schema_migrations WHERE version >= 123`); err != nil {
		t.Fatalf("unrecord migration 123: %v", err)
	}
	if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
		t.Fatalf("second migrateDB: %v", err)
	}

	if got := s.GetSessionConversation("legacy-session"); got != (SessionConversation{NativeID: "native-legacy"}) {
		t.Fatalf("migrated binding = %+v, want native ID with an empty path", got)
	}
}

func TestMigration145AdoptsGardenDispatchForAutomationContinuity(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "test.db")
	s, err := newStoreAtVersion(dbPath, 167)
	if err != nil {
		t.Fatalf("NewWithDB: %v", err)
	}
	defer s.Close()

	if _, err := s.db.Exec(`ALTER TABLE automation_runs ADD COLUMN launched_at TEXT NOT NULL DEFAULT ''; ALTER TABLE automation_runs ADD COLUMN fix_agent TEXT NOT NULL DEFAULT ''; ALTER TABLE automation_runs ADD COLUMN fix_directory TEXT NOT NULL DEFAULT ''`); err != nil {
		t.Fatal(err)
	}
	now := time.Date(2026, 9, 8, 10, 0, 0, 0, time.UTC)
	profile, _ := s.MostRecentlyUsedProfile()
	def, err := s.UpsertAutomationDefinition(0, "Review", `{}`, profile.ID, now)
	if err != nil {
		t.Fatal(err)
	}
	run, _, err := s.ClaimScheduledAutomationRun(def.ID, "scheduled:one", "singleton", def.Revision, `{}`, `{}`, now, AutomationRunReservation{
		RunID: "run-1", OccurrenceID: "occ-1", SeedID: "s-old000", SessionID: "session-1",
	}, nil)
	if err != nil {
		t.Fatal(err)
	}

	if _, err := s.db.Exec(`INSERT INTO tickets(id,title,status,assignee,automation_run_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?)`, "legacy-ticket", "Review", "working", run.SessionID, run.ID, formatStoredTime(now), formatStoredTime(now)); err != nil {
		t.Fatal(err)
	}

	if _, err := defineLegacyDocumentCollection(s, garden.DispatchesSchema(), now); err != nil {
		t.Fatal(err)
	}
	dispatches, found, err := legacyDocumentCollection(s, garden.Namespace, garden.CollectionDispatches)
	if err != nil || !found {
		t.Fatalf("load dispatch collection: found=%v err=%v", found, err)
	}
	if _, err := s.PutDocument(*dispatches, string(run.SessionID), []byte(`{"session_id":"session-1","crown":"s-live01"}`), now, nil); err != nil {
		t.Fatal(err)
	}

	if _, err := s.db.Exec(`
		UPDATE automation_runs SET seed_id='',ticket_id='legacy-ticket' WHERE id='run-1';
		UPDATE automation_continuity_bindings SET seed_id='',origin_run_id='',ticket_id='legacy-ticket' WHERE definition_id=1;
		DELETE FROM schema_migrations WHERE version>=145;
	`); err != nil {
		t.Fatalf("rewind migration 145: %v", err)
	}

	if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
		t.Fatalf("migrateDB: %v", err)
	}
	migratedRun, err := s.GetAutomationRun(run.ID)
	if err != nil {
		t.Fatal(err)
	}
	binding, err := s.GetActiveAutomationContinuityBinding(def.ID, "singleton")
	if err != nil {
		t.Fatal(err)
	}
	if migratedRun == nil || binding == nil || migratedRun.SeedID != "s-live01" || binding.SeedID != "s-live01" || binding.OriginRunID != run.ID {
		t.Fatalf("migrated run=%#v binding=%#v", migratedRun, binding)
	}
}
