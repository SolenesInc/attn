package store

import (
	"database/sql"
	"errors"
	"fmt"
	"log"
	"path/filepath"

	"github.com/victorarias/attn/internal/protocol"
)

const MirrorDBFileName = "mirror.db"

func MirrorDBPath(homePath string) string {
	if homePath == "" || homePath == ":memory:" {
		return ":memory:"
	}
	return filepath.Join(filepath.Dir(homePath), MirrorDBFileName)
}

const mirrorSchemaV1SQL = `
CREATE TABLE IF NOT EXISTS mirror_meta (
	singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
	home_id TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS sessions (
	id TEXT PRIMARY KEY,
	user_label TEXT NOT NULL,
	directory TEXT NOT NULL,
	agent TEXT NOT NULL DEFAULT 'codex',
	resume_session_id TEXT NOT NULL DEFAULT '',
	closed_intentionally_at TEXT NOT NULL DEFAULT '',
	launch_intent TEXT NOT NULL DEFAULT '',
	parent_session_id TEXT NOT NULL DEFAULT '',
	context_window_cap INTEGER NOT NULL DEFAULT 0,
	activity TEXT NOT NULL DEFAULT '',
	activity_at TEXT NOT NULL DEFAULT '',
	activity_cursor TEXT NOT NULL DEFAULT '',
	transcript_path TEXT NOT NULL DEFAULT '',
	closed_at TEXT NOT NULL DEFAULT '',
	closed_by TEXT NOT NULL DEFAULT '',
	close_reason TEXT NOT NULL DEFAULT '',
	launched_at TEXT NOT NULL DEFAULT '',
	profile_id TEXT NOT NULL DEFAULT '',
	last_desktop_id TEXT NOT NULL DEFAULT '',
	succeeds TEXT NOT NULL DEFAULT '',
	priority INTEGER NOT NULL DEFAULT 0,
	created_at TEXT NOT NULL DEFAULT '',
	host TEXT NOT NULL DEFAULT '',
	command_terminal INTEGER NOT NULL DEFAULT 0,
	member_key TEXT NOT NULL DEFAULT '',
	lifetime TEXT NOT NULL DEFAULT 'terminal',
	kind TEXT NOT NULL DEFAULT 'terminal'
);
CREATE INDEX IF NOT EXISTS idx_sessions_closed_at ON sessions(closed_at, id);
CREATE INDEX IF NOT EXISTS idx_sessions_profile_id ON sessions(profile_id);

CREATE TABLE IF NOT EXISTS terminal_bindings (
	terminal_id TEXT PRIMARY KEY,
	session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
	ask_id TEXT,
	move_check TEXT,
	chat_sign_in_agent TEXT,
	chat_sign_in_provider TEXT
);
CREATE INDEX IF NOT EXISTS idx_terminal_bindings_session ON terminal_bindings(session_id);

CREATE TABLE IF NOT EXISTS session_runtime (
	session_id TEXT PRIMARY KEY,
	state TEXT NOT NULL DEFAULT 'launching',
	state_since TEXT NOT NULL DEFAULT '',
	state_updated_at TEXT NOT NULL DEFAULT '',
	last_seen TEXT NOT NULL DEFAULT '',
	branch TEXT,
	is_worktree INTEGER NOT NULL DEFAULT 0,
	main_repo TEXT,
	repository TEXT NOT NULL DEFAULT '',
	agent_metadata TEXT NOT NULL DEFAULT '',
	agent_driver_plugin_name TEXT NOT NULL DEFAULT '',
	agent_driver_run_id TEXT NOT NULL DEFAULT '',
	agent_driver_report_seq INTEGER NOT NULL DEFAULT 0,
	turn_settled_at TEXT NOT NULL DEFAULT '',
	turn_opened_at TEXT NOT NULL DEFAULT '',
	turn_snoozed_until TEXT NOT NULL DEFAULT '',
	turn_agent_at TEXT NOT NULL DEFAULT '',
	turn_requested_at TEXT NOT NULL DEFAULT '',
	last_model_request_at TEXT,
	harness_title TEXT NOT NULL DEFAULT '',
	session_cost_json TEXT NOT NULL DEFAULT '',
	pending_conversations TEXT NOT NULL DEFAULT '',
	pull_requests TEXT NOT NULL DEFAULT '',
	live INTEGER NOT NULL DEFAULT 0,
	agent TEXT NOT NULL DEFAULT '',
	conversation_native_id TEXT NOT NULL DEFAULT '',
	conversation_transcript_path TEXT NOT NULL DEFAULT '',
	agent_driver_transcript_path TEXT NOT NULL DEFAULT '',
	repository_origin TEXT NOT NULL DEFAULT '',
	file_reports TEXT NOT NULL DEFAULT '',
	server_completion INTEGER NOT NULL DEFAULT 0,
	agent_driver_route TEXT NOT NULL DEFAULT '',
	turn_capture_at TEXT NOT NULL DEFAULT '',
	background TEXT NOT NULL DEFAULT '',
	notification_stop INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_session_runtime_repository ON session_runtime(repository);

CREATE TABLE IF NOT EXISTS settings (
	key TEXT PRIMARY KEY,
	value TEXT
);

CREATE TABLE IF NOT EXISTS approval_rules (
	id TEXT PRIMARY KEY,
	profile_id TEXT NOT NULL,
	tool TEXT NOT NULL,
	pattern TEXT NOT NULL,
	scope TEXT NOT NULL CHECK (scope IN ('session', 'always')),
	made_in TEXT NOT NULL,
	made_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS approval_rules_by_session ON approval_rules(made_in) WHERE scope = 'session';
CREATE UNIQUE INDEX IF NOT EXISTS approval_rules_once ON approval_rules(profile_id, scope, CASE scope WHEN 'session' THEN made_in ELSE '' END, tool, pattern);
`

var errMirrorSchemaMismatch = errors.New("mirror.db schema mismatch")

var mirrorMigrations = []auxMigration{
	{
		version: 1,
		desc:    "initial mirror schema",
		apply: func(tx *sql.Tx) error {
			if _, err := tx.Exec(mirrorSchemaV1SQL); err != nil {
				return fmt.Errorf("init mirror.db schema: %w", err)
			}
			if _, err := tx.Exec(`DROP VIEW IF EXISTS sessions_with_runtime`); err != nil {
				return fmt.Errorf("init mirror.db view: %w", err)
			}
			if _, err := tx.Exec(sessionsWithRuntimeViewSQL); err != nil {
				return fmt.Errorf("init mirror.db view: %w", err)
			}
			return nil
		},
	},
}

func LatestMirrorSchemaVersion() int {
	if len(mirrorMigrations) == 0 {
		return 0
	}
	return mirrorMigrations[len(mirrorMigrations)-1].version
}

func openMirrorDB(dbPath string, writes *tableWrites) (*sql.DB, error) {
	return openMirrorDBWithMigrations(dbPath, writes, mirrorMigrations)
}

func openMirrorDBWithMigrations(dbPath string, writes *tableWrites, migs []auxMigration) (*sql.DB, error) {
	var onUpdate func(op int, database, table string)
	if writes != nil {
		onUpdate = func(_ int, _, table string) {
			if table == "sessions" || table == "session_runtime" {
				writes.sessions.Add(1)
			}
		}
	}
	db, err := connectAuxSQLite(dbPath, onUpdate)
	if err != nil {
		return nil, err
	}
	if err := migrateMirrorDB(db, dbPath, migs); err != nil {
		_ = db.Close()
		if dbPath == ":memory:" || !errors.Is(err, errMirrorSchemaMismatch) {
			return nil, err
		}
		log.Printf("[store] rebuilding ephemeral mirror.db at %s after schema mismatch: %v", dbPath, err)
		removeSQLiteFiles(dbPath)
		db, err = connectAuxSQLite(dbPath, onUpdate)
		if err != nil {
			return nil, err
		}
		if err := migrateMirrorDB(db, dbPath, migs); err != nil {
			_ = db.Close()
			return nil, err
		}
	}
	return db, nil
}

func migrateMirrorDB(db *sql.DB, dbPath string, migs []auxMigration) error {
	hasMigrations, err := dbTableExists(db, "schema_migrations")
	if err != nil {
		return fmt.Errorf("inspect mirror.db schema: %w", err)
	}
	if !hasMigrations {
		var objects int
		if err := db.QueryRow(`SELECT count(*) FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%'`).Scan(&objects); err != nil {
			return fmt.Errorf("inspect mirror.db objects: %w", err)
		}
		if objects > 0 {
			return fmt.Errorf("%w: mirror.db at %s has unversioned schema", errMirrorSchemaMismatch, dbPath)
		}
	}
	if err := runAuxMigrations(db, dbPath, MirrorDBFileName, migs); err != nil {
		if errors.Is(err, errAuxSchemaUnsupported) {
			return fmt.Errorf("%w: %v", errMirrorSchemaMismatch, err)
		}
		return fmt.Errorf("%w: %v", errMirrorSchemaMismatch, err)
	}
	return nil
}

func hasLegacyMirrorRows(homeDB *sql.DB) (bool, error) {
	hasSessionsCopiedFrom, err := dbColumnExists(homeDB, "sessions", "copied_from")
	if err != nil || !hasSessionsCopiedFrom {
		return false, err
	}
	for _, query := range []string{
		`SELECT EXISTS(SELECT 1 FROM sessions WHERE copied_from != '')`,
		`SELECT EXISTS(SELECT 1 FROM settings WHERE copied_from != '')`,
		`SELECT EXISTS(SELECT 1 FROM approval_rules WHERE copied_from != '')`,
		`SELECT EXISTS(SELECT 1 FROM session_runtime WHERE home_id != '')`,
	} {
		var exists bool
		if err := homeDB.QueryRow(query).Scan(&exists); err != nil {
			return false, err
		}
		if exists {
			return true, nil
		}
	}
	return false, nil
}

func exportMirrorDataFromLegacy(homeDB, mirrorDB *sql.DB) error {
	var homeID string
	for _, query := range []string{
		`SELECT copied_from FROM sessions WHERE copied_from != '' LIMIT 1`,
		`SELECT copied_from FROM settings WHERE copied_from != '' LIMIT 1`,
		`SELECT copied_from FROM approval_rules WHERE copied_from != '' LIMIT 1`,
		`SELECT home_id FROM session_runtime WHERE home_id != '' LIMIT 1`,
	} {
		err := homeDB.QueryRow(query).Scan(&homeID)
		if err == nil && homeID != "" {
			break
		}
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return err
		}
	}

	tx, err := mirrorDB.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if homeID != "" {
		if _, err := tx.Exec(`INSERT OR REPLACE INTO mirror_meta (singleton, home_id) VALUES (1, ?)`, homeID); err != nil {
			return fmt.Errorf("export mirror meta: %w", err)
		}
	}
	if err := copyTableRows(homeDB, tx, "sessions", "sessions", `copied_from != ''`); err != nil {
		return fmt.Errorf("export mirror sessions: %w", err)
	}
	if err := copyTableRows(homeDB, tx, "terminal_bindings", "terminal_bindings", `session_id IN (SELECT id FROM sessions WHERE copied_from != '')`); err != nil {
		return fmt.Errorf("export mirror terminal_bindings: %w", err)
	}
	if err := copyTableRows(homeDB, tx, "session_runtime", "session_runtime", `home_id != '' OR session_id IN (SELECT id FROM sessions WHERE copied_from != '')`); err != nil {
		return fmt.Errorf("export mirror session_runtime: %w", err)
	}
	if err := copyTableRows(homeDB, tx, "settings", "settings", `copied_from != ''`); err != nil {
		return fmt.Errorf("export mirror settings: %w", err)
	}
	if err := copyTableRows(homeDB, tx, "approval_rules", "approval_rules", `copied_from != ''`); err != nil {
		return fmt.Errorf("export mirror approval_rules: %w", err)
	}
	return tx.Commit()
}

type mirrorState struct {
	homeID          string
	sessions        map[protocol.SessionID]bool
	runtimeSessions map[protocol.SessionID]bool
	settings        map[string]string
	hasData         bool
}

func loadMirrorState(mirrorDB *sql.DB) (mirrorState, error) {
	state := mirrorState{
		sessions:        make(map[protocol.SessionID]bool),
		runtimeSessions: make(map[protocol.SessionID]bool),
		settings:        make(map[string]string),
	}
	if mirrorDB == nil {
		return state, nil
	}
	err := mirrorDB.QueryRow(`SELECT home_id FROM mirror_meta WHERE singleton = 1`).Scan(&state.homeID)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return state, fmt.Errorf("read mirror meta: %w", err)
	}

	rows, err := mirrorDB.Query(`SELECT id FROM sessions`)
	if err != nil {
		return state, fmt.Errorf("read mirror sessions: %w", err)
	}
	for rows.Next() {
		var id protocol.SessionID
		if err := rows.Scan(&id); err != nil {
			rows.Close()
			return state, err
		}
		state.sessions[id] = true
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return state, err
	}

	rtRows, err := mirrorDB.Query(`SELECT session_id FROM session_runtime`)
	if err != nil {
		return state, fmt.Errorf("read mirror session runtime: %w", err)
	}
	for rtRows.Next() {
		var id protocol.SessionID
		if err := rtRows.Scan(&id); err != nil {
			rtRows.Close()
			return state, err
		}
		state.runtimeSessions[id] = true
	}
	rtRows.Close()
	if err := rtRows.Err(); err != nil {
		return state, err
	}

	settingRows, err := mirrorDB.Query(`SELECT key, value FROM settings`)
	if err != nil {
		return state, fmt.Errorf("read mirror settings: %w", err)
	}
	for settingRows.Next() {
		var key string
		var value sql.NullString
		if err := settingRows.Scan(&key, &value); err != nil {
			settingRows.Close()
			return state, err
		}
		state.settings[key] = value.String
	}
	settingRows.Close()
	if err := settingRows.Err(); err != nil {
		return state, err
	}

	var rulesOrBindings bool
	if err := mirrorDB.QueryRow(`SELECT EXISTS(SELECT 1 FROM approval_rules) OR EXISTS(SELECT 1 FROM terminal_bindings)`).Scan(&rulesOrBindings); err != nil {
		return state, err
	}
	state.hasData = state.homeID != "" || len(state.sessions) > 0 || len(state.runtimeSessions) > 0 || len(state.settings) > 0 || rulesOrBindings
	return state, nil
}

func wipeMirrorTx(tx *sql.Tx) error {
	for _, stmt := range []string{
		`DELETE FROM terminal_bindings`,
		`DELETE FROM session_runtime`,
		`DELETE FROM sessions`,
		`DELETE FROM approval_rules`,
		`DELETE FROM settings`,
		`DELETE FROM mirror_meta`,
	} {
		if _, err := tx.Exec(stmt); err != nil {
			return err
		}
	}
	return nil
}
