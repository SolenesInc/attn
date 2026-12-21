package store

import (
	"database/sql"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	sqlite3 "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/setting"
)

const MachineDBFileName = "machine.db"

func MachineDBPath(homePath string) string {
	if homePath == "" || homePath == ":memory:" {
		return ":memory:"
	}
	return filepath.Join(filepath.Dir(homePath), MachineDBFileName)
}

func isMachineSetting(key string) bool {
	return setting.ClassOf(key) == setting.Machine && key != setting.DisabledPlugins.Key
}

const machineSchemaSQL = `
CREATE TABLE IF NOT EXISTS schema_migrations (
	version INTEGER PRIMARY KEY,
	applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS machine_identity (
	singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
	id TEXT NOT NULL,
	name TEXT NOT NULL DEFAULT '',
	added_at TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS machine_settings (
	key TEXT PRIMARY KEY,
	value TEXT
);

CREATE TABLE IF NOT EXISTS worktrees (
	path TEXT PRIMARY KEY,
	branch TEXT NOT NULL,
	main_repo TEXT NOT NULL,
	created_at TEXT NOT NULL,
	origin TEXT NOT NULL DEFAULT '',
	pinned_at TEXT NOT NULL DEFAULT '',
	observed_at TEXT NOT NULL DEFAULT '',
	head_sha TEXT NOT NULL DEFAULT '',
	detached INTEGER NOT NULL DEFAULT 0,
	dirty INTEGER NOT NULL DEFAULT 0,
	dirty_files INTEGER NOT NULL DEFAULT 0,
	stashes INTEGER NOT NULL DEFAULT 0,
	unpushed INTEGER NOT NULL DEFAULT 0,
	merged_signal TEXT NOT NULL DEFAULT '',
	prunable INTEGER NOT NULL DEFAULT 0,
	last_activity_at TEXT NOT NULL DEFAULT '',
	sweep_status TEXT NOT NULL DEFAULT '',
	sweep_reason TEXT NOT NULL DEFAULT '',
	sweep_at TEXT NOT NULL DEFAULT '',
	refresh_error TEXT NOT NULL DEFAULT '',
	setup_plugins TEXT
);

CREATE TABLE IF NOT EXISTS monitored_worktree_repositories (
	main_repo TEXT PRIMARY KEY NOT NULL
);

CREATE TABLE IF NOT EXISTS forgotten_worktree_pins (
	path TEXT PRIMARY KEY NOT NULL,
	main_repo TEXT NOT NULL,
	pinned_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS repo_integration_branches (
	main_repo TEXT PRIMARY KEY,
	branch TEXT NOT NULL,
	source TEXT NOT NULL,
	resolved_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS repo_merged_branches (
	main_repo TEXT NOT NULL,
	branch TEXT NOT NULL,
	merged_at TEXT NOT NULL DEFAULT '',
	number INTEGER NOT NULL DEFAULT 0,
	url TEXT NOT NULL DEFAULT '',
	head_sha TEXT NOT NULL DEFAULT '',
	observed_at TEXT NOT NULL,
	PRIMARY KEY (main_repo, branch)
);

CREATE TABLE IF NOT EXISTS worktree_sweep_log (
	id TEXT PRIMARY KEY,
	path TEXT NOT NULL,
	main_repo TEXT NOT NULL,
	branch TEXT NOT NULL DEFAULT '',
	action TEXT NOT NULL,
	reason TEXT NOT NULL DEFAULT '',
	at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_worktree_sweep_log_at ON worktree_sweep_log(at DESC, id DESC);

CREATE TABLE IF NOT EXISTS saved_checkouts (
	generation TEXT PRIMARY KEY,
	main_repo TEXT NOT NULL,
	path TEXT NOT NULL,
	branch TEXT NOT NULL,
	phase TEXT NOT NULL,
	ref TEXT NOT NULL,
	git_commit TEXT NOT NULL DEFAULT '',
	head TEXT NOT NULL DEFAULT '',
	git_dir TEXT NOT NULL DEFAULT '',
	ignored TEXT NOT NULL DEFAULT '[]',
	failure TEXT NOT NULL DEFAULT '',
	created_at TEXT NOT NULL,
	updated_at TEXT NOT NULL,
	setup_plugins TEXT,
	setup TEXT NOT NULL DEFAULT '[]',
	owner_profile TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS saved_checkouts_branch ON saved_checkouts(main_repo, branch);
CREATE INDEX IF NOT EXISTS saved_checkouts_path ON saved_checkouts(path);

CREATE TABLE IF NOT EXISTS adapter_terminals (
	terminal_id TEXT PRIMARY KEY,
	owner TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS supervised_parks (
	child TEXT PRIMARY KEY,
	parked_at TEXT NOT NULL,
	restart_attempt INTEGER NOT NULL DEFAULT 0,
	exit_at TEXT NOT NULL DEFAULT '',
	exit_code INTEGER,
	exit_signal TEXT NOT NULL DEFAULT '',
	exit_error TEXT NOT NULL DEFAULT ''
);
`

func connectAuxSQLite(dbPath string, onUpdate func(op int, database, table string)) (*sql.DB, error) {
	if dbPath != ":memory:" {
		if err := os.MkdirAll(filepath.Dir(dbPath), 0o700); err != nil {
			return nil, err
		}
		if err := ensurePrivateSQLiteFile(dbPath); err != nil {
			return nil, err
		}
	}
	driver := &sqlite3.SQLiteDriver{}
	if onUpdate != nil {
		driver.ConnectHook = func(conn *sqlite3.SQLiteConn) error {
			conn.RegisterUpdateHook(func(op int, database, table string, _ int64) {
				if database == "main" {
					onUpdate(op, database, table)
				}
			})
			return nil
		}
	}
	db := sql.OpenDB(&sqliteConnector{
		driver: driver,
		dsn:    sqliteDSN(dbPath),
		file:   dbPath != ":memory:",
	})
	if dbPath == ":memory:" {
		db.SetMaxOpenConns(1)
		db.SetMaxIdleConns(1)
	} else {
		db.SetMaxOpenConns(sqliteFileConnectionPoolSize)
		db.SetMaxIdleConns(sqliteFileConnectionPoolSize)
	}
	return db, nil
}

func openMachineDB(dbPath string) (*sql.DB, error) {
	db, err := connectAuxSQLite(dbPath, nil)
	if err != nil {
		return nil, err
	}
	if err := initMachineSchema(db); err != nil {
		_ = db.Close()
		return nil, err
	}
	return db, nil
}

func initMachineSchema(db *sql.DB) error {
	tx, err := db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(machineSchemaSQL); err != nil {
		return fmt.Errorf("init machine.db schema: %w", err)
	}
	if _, err := tx.Exec(`INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, datetime('now'))`); err != nil {
		return fmt.Errorf("record machine.db schema version: %w", err)
	}
	return tx.Commit()
}

type machineIdentity struct {
	id      string
	name    string
	addedAt string
}

func readMachineIdentity(db *sql.DB) (machineIdentity, bool, error) {
	var ident machineIdentity
	err := db.QueryRow(`SELECT id, name, added_at FROM machine_identity WHERE singleton = 1`).Scan(&ident.id, &ident.name, &ident.addedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return machineIdentity{}, false, nil
	}
	if err != nil {
		return machineIdentity{}, false, err
	}
	return ident, ident.id != "", nil
}

func seedMachineIdentity(db *sql.DB, ident machineIdentity) error {
	if ident.id == "" {
		return nil
	}
	_, err := db.Exec(`INSERT OR IGNORE INTO machine_identity (singleton, id, name, added_at) VALUES (1, ?, ?, ?)`, ident.id, ident.name, ident.addedAt)
	return err
}

func readHomeSelfIdentity(homeDB *sql.DB) (machineIdentity, bool, error) {
	if !machinesTableExists(homeDB) {
		return machineIdentity{}, false, nil
	}
	var ident machineIdentity
	err := homeDB.QueryRow(`SELECT id, name, added_at FROM machines WHERE transport = 'self'`).Scan(&ident.id, &ident.name, &ident.addedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return machineIdentity{}, false, nil
	}
	if err != nil {
		return machineIdentity{}, false, err
	}
	return ident, ident.id != "", nil
}

func readMachineSettings(db *sql.DB) (map[string]string, error) {
	rows, err := db.Query(`SELECT key, value FROM machine_settings`)
	if err != nil {
		return nil, fmt.Errorf("read machine settings: %w", err)
	}
	defer rows.Close()
	settings := make(map[string]string)
	for rows.Next() {
		var key string
		var value sql.NullString
		if err := rows.Scan(&key, &value); err != nil {
			return nil, fmt.Errorf("read machine settings: %w", err)
		}
		settings[key] = value.String
	}
	return settings, rows.Err()
}

func exportMachineDataFromLegacy(homeDB, machineDB *sql.DB) error {
	if _, hasIdentity, err := readMachineIdentity(machineDB); err != nil {
		return err
	} else if hasIdentity {
		return nil
	}

	ident, hasSelf, err := readHomeSelfIdentity(homeDB)
	if err != nil {
		return err
	}

	tx, err := machineDB.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if hasSelf {
		if _, err := tx.Exec(`INSERT OR IGNORE INTO machine_identity (singleton, id, name, added_at) VALUES (1, ?, ?, ?)`, ident.id, ident.name, ident.addedAt); err != nil {
			return fmt.Errorf("export machine identity: %w", err)
		}
	}

	for _, table := range legacyMachineTables {
		if err := copyTableRows(homeDB, tx, table, table, ""); err != nil {
			return fmt.Errorf("export machine table %s: %w", table, err)
		}
	}

	hasCopiedFrom, err := dbColumnExists(homeDB, "settings", "copied_from")
	if err != nil {
		return err
	}
	settingsQuery := `SELECT key, value FROM settings`
	if hasCopiedFrom {
		settingsQuery += ` WHERE copied_from = ''`
	}
	rows, err := homeDB.Query(settingsQuery)
	if err != nil {
		return fmt.Errorf("read legacy settings: %w", err)
	}
	for rows.Next() {
		var key string
		var value sql.NullString
		if err := rows.Scan(&key, &value); err != nil {
			rows.Close()
			return err
		}
		if !isMachineSetting(key) {
			continue
		}
		if _, err := tx.Exec(`INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)`, key, value); err != nil {
			rows.Close()
			return fmt.Errorf("export machine setting %q: %w", key, err)
		}
	}
	if err := rows.Err(); err != nil {
		rows.Close()
		return err
	}
	rows.Close()

	return tx.Commit()
}

func dbTableExists(db *sql.DB, table string) (bool, error) {
	var count int
	err := db.QueryRow(`SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?`, table).Scan(&count)
	return count > 0, err
}

func dbColumnExists(db *sql.DB, table, column string) (bool, error) {
	cols, err := dbTableColumns(db, table)
	if err != nil {
		return false, err
	}
	for _, col := range cols {
		if col == column {
			return true, nil
		}
	}
	return false, nil
}

func dbTableColumns(q interface {
	Query(string, ...any) (*sql.Rows, error)
}, table string) ([]string, error) {
	rows, err := q.Query(`SELECT name FROM pragma_table_info(?) ORDER BY cid`, table)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var cols []string
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			return nil, err
		}
		cols = append(cols, name)
	}
	return cols, rows.Err()
}

func copyTableRows(srcDB *sql.DB, dstTx *sql.Tx, srcTable, dstTable, where string, args ...any) error {
	exists, err := dbTableExists(srcDB, srcTable)
	if err != nil || !exists {
		return err
	}
	srcCols, err := dbTableColumns(srcDB, srcTable)
	if err != nil {
		return err
	}
	dstCols, err := dbTableColumns(dstTx, dstTable)
	if err != nil {
		return err
	}
	dstSet := make(map[string]bool, len(dstCols))
	for _, col := range dstCols {
		dstSet[col] = true
	}
	var common []string
	for _, col := range srcCols {
		if dstSet[col] {
			common = append(common, col)
		}
	}
	if len(common) == 0 {
		return nil
	}
	colList := strings.Join(common, ", ")
	selectSQL := `SELECT ` + colList + ` FROM ` + srcTable
	if where != "" {
		selectSQL += ` WHERE ` + where
	}
	rows, err := srcDB.Query(selectSQL, args...)
	if err != nil {
		return err
	}
	defer rows.Close()

	placeholders := strings.TrimSuffix(strings.Repeat("?, ", len(common)), ", ")
	insertSQL := `INSERT OR REPLACE INTO ` + dstTable + ` (` + colList + `) VALUES (` + placeholders + `)`
	stmt, err := dstTx.Prepare(insertSQL)
	if err != nil {
		return err
	}
	defer stmt.Close()

	values := make([]any, len(common))
	targets := make([]any, len(common))
	for i := range values {
		targets[i] = &values[i]
	}
	for rows.Next() {
		if err := rows.Scan(targets...); err != nil {
			return err
		}
		if _, err := stmt.Exec(values...); err != nil {
			return err
		}
	}
	return rows.Err()
}
