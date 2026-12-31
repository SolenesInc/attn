package store

import (
	"database/sql"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/protocol"
)

const MirrorDBFileName = "mirror.db"

func MirrorDBPath(homePath string) string {
	if homePath == "" || homePath == ":memory:" {
		return ":memory:"
	}
	return filepath.Join(filepath.Dir(homePath), MirrorDBFileName)
}

type mirrorTableSpec struct {
	name        string
	copyTable   protocol.CopyTable
	primaryKey  string
	legacyWhere string
}

var mirrorTableSpecs = []mirrorTableSpec{
	{
		name:        "terminal_bindings",
		copyTable:   protocol.CopyTableTerminalBindings,
		primaryKey:  "terminal_id",
		legacyWhere: `session_id IN (SELECT id FROM sessions WHERE copied_from != '')`,
	},
	{
		name:        "session_runtime",
		primaryKey:  "session_id",
		legacyWhere: `home_id != '' OR session_id IN (SELECT id FROM sessions WHERE copied_from != '')`,
	},
	{
		name:        "sessions",
		copyTable:   protocol.CopyTableSessions,
		primaryKey:  "id",
		legacyWhere: `copied_from != ''`,
	},
	{
		name:        "approval_rules",
		copyTable:   protocol.CopyTableApprovalRules,
		primaryKey:  "id",
		legacyWhere: `copied_from != ''`,
	},
	{
		name:        "settings",
		copyTable:   protocol.CopyTableSettings,
		primaryKey:  "key",
		legacyWhere: `copied_from != ''`,
	},
}

const mirrorMetaTableSQL = `CREATE TABLE IF NOT EXISTS mirror_meta (
	singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
	home_id TEXT NOT NULL DEFAULT ''
)`

const mirrorViewName = "sessions_with_runtime"

type mirrorColumnInfo struct {
	name      string
	colType   string
	notNull   int
	dfltValue sql.NullString
	pk        int
}

type canonicalMirrorDDL struct {
	tables   map[string]string
	columns  map[string][]mirrorColumnInfo
	indexes  []string
	viewSQL  string
	metaCols []mirrorColumnInfo
}

var canonicalMirrorSchema = sync.OnceValues(extractCanonicalMirrorSchema)

func extractCanonicalMirrorSchema() (canonicalMirrorDDL, error) {
	image, err := migratedSchemaImage()
	if err != nil {
		return canonicalMirrorDDL{}, fmt.Errorf("load canonical home schema for mirror.db: %w", err)
	}
	ddl := canonicalMirrorDDL{
		tables:  make(map[string]string, len(mirrorTableSpecs)),
		columns: make(map[string][]mirrorColumnInfo, len(mirrorTableSpecs)),
		metaCols: []mirrorColumnInfo{
			{name: "singleton", colType: "INTEGER", notNull: 0, pk: 1},
			{name: "home_id", colType: "TEXT", notNull: 1, dfltValue: sql.NullString{String: "''", Valid: true}, pk: 0},
		},
	}
	err = withImage(image, func(db *sql.DB) error {
		for _, spec := range mirrorTableSpecs {
			var tableSQL string
			if err := db.QueryRow(`SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?`, spec.name).Scan(&tableSQL); err != nil {
				return fmt.Errorf("read canonical DDL for %s: %w", spec.name, err)
			}
			ddl.tables[spec.name] = tableSQL
			cols, err := readTableColumnInfo(db, spec.name)
			if err != nil {
				return fmt.Errorf("read canonical columns for %s: %w", spec.name, err)
			}
			ddl.columns[spec.name] = cols
		}
		indexes, err := readMirrorIndexes(db)
		if err != nil {
			return fmt.Errorf("read canonical mirror indexes: %w", err)
		}
		ddl.indexes = indexes
		if err := db.QueryRow(`SELECT sql FROM sqlite_master WHERE type = 'view' AND name = ?`, mirrorViewName).Scan(&ddl.viewSQL); err != nil {
			return fmt.Errorf("read canonical view %s: %w", mirrorViewName, err)
		}
		return nil
	})
	if err != nil {
		return canonicalMirrorDDL{}, err
	}
	return ddl, nil
}

func readMirrorIndexes(q interface {
	Query(string, ...any) (*sql.Rows, error)
}) ([]string, error) {
	tableSet := make(map[string]bool, len(mirrorTableSpecs))
	for _, spec := range mirrorTableSpecs {
		tableSet[spec.name] = true
	}
	rows, err := q.Query(`SELECT tbl_name, sql FROM sqlite_master WHERE type = 'index' AND sql IS NOT NULL ORDER BY name`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var indexes []string
	for rows.Next() {
		var tblName, indexSQL string
		if err := rows.Scan(&tblName, &indexSQL); err != nil {
			return nil, err
		}
		if tableSet[tblName] {
			indexes = append(indexes, strings.TrimSpace(indexSQL))
		}
	}
	return indexes, rows.Err()
}

func readTableColumnInfo(q interface {
	Query(string, ...any) (*sql.Rows, error)
}, table string) ([]mirrorColumnInfo, error) {
	rows, err := q.Query(`SELECT name, type, "notnull", dflt_value, pk FROM pragma_table_info(?) ORDER BY cid`, table)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var cols []mirrorColumnInfo
	for rows.Next() {
		var col mirrorColumnInfo
		if err := rows.Scan(&col.name, &col.colType, &col.notNull, &col.dfltValue, &col.pk); err != nil {
			return nil, err
		}
		cols = append(cols, col)
	}
	return cols, rows.Err()
}

func (d canonicalMirrorDDL) statements() []string {
	stmts := make([]string, 0, 2+len(mirrorTableSpecs)+len(d.indexes)+1)
	stmts = append(stmts, mirrorMetaTableSQL)
	for _, spec := range slices.Backward(mirrorTableSpecs) {
		stmts = append(stmts, d.tables[spec.name])
	}
	stmts = append(stmts, d.indexes...)
	stmts = append(stmts, `DROP VIEW IF EXISTS `+mirrorViewName, d.viewSQL)
	return stmts
}

func applyCanonicalMirrorSchema(exec interface {
	Exec(string, ...any) (sql.Result, error)
}) error {
	schema, err := canonicalMirrorSchema()
	if err != nil {
		return err
	}
	for _, stmt := range schema.statements() {
		if _, err := exec.Exec(stmt); err != nil {
			return fmt.Errorf("init mirror.db schema: %w", err)
		}
	}
	return nil
}

func verifyMirrorSchemaParity(db *sql.DB) error {
	schema, err := canonicalMirrorSchema()
	if err != nil {
		return err
	}
	metaCols, err := readTableColumnInfo(db, "mirror_meta")
	if err != nil {
		return fmt.Errorf("inspect mirror_meta columns: %w", err)
	}
	if !slices.Equal(metaCols, schema.metaCols) {
		return fmt.Errorf("%w: table mirror_meta differs from canonical schema", errMirrorSchemaMismatch)
	}
	for _, spec := range mirrorTableSpecs {
		got, err := readTableColumnInfo(db, spec.name)
		if err != nil {
			return fmt.Errorf("inspect mirror.db %s columns: %w", spec.name, err)
		}
		if !slices.Equal(got, schema.columns[spec.name]) {
			return fmt.Errorf("%w: table %s differs from canonical home schema", errMirrorSchemaMismatch, spec.name)
		}
	}
	gotIndexes, err := readMirrorIndexes(db)
	if err != nil {
		return fmt.Errorf("inspect mirror.db indexes: %w", err)
	}
	if !slices.Equal(gotIndexes, schema.indexes) {
		return fmt.Errorf("%w: indexes differ from canonical home schema", errMirrorSchemaMismatch)
	}
	var viewSQL string
	if err := db.QueryRow(`SELECT sql FROM sqlite_master WHERE type = 'view' AND name = ?`, mirrorViewName).Scan(&viewSQL); err != nil {
		return fmt.Errorf("%w: missing view %s: %v", errMirrorSchemaMismatch, mirrorViewName, err)
	}
	if strings.TrimSpace(viewSQL) != strings.TrimSpace(schema.viewSQL) {
		return fmt.Errorf("%w: view %s differs from canonical home schema", errMirrorSchemaMismatch, mirrorViewName)
	}
	return nil
}

var errMirrorSchemaMismatch = errors.New("mirror.db schema mismatch")

var mirrorMigrations = []auxMigration{
	{
		version: 1,
		desc:    "initial mirror schema",
		apply: func(tx *sql.Tx) error {
			return applyCanonicalMirrorSchema(tx)
		},
	},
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
		if dbPath == ":memory:" || !errors.Is(err, errMirrorSchemaMismatch) {
			_ = db.Close()
			return nil, err
		}
		log.Printf("[store] rebuilding mirror.db at %s with this build's schema: %v", dbPath, err)
		if err := rebuildMirrorDB(db, dbPath, migs); err != nil {
			return nil, fmt.Errorf("rebuild mirror.db at %s: %w", dbPath, err)
		}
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

func rebuildMirrorDB(previous *sql.DB, dbPath string, migs []auxMigration) error {
	staging := dbPath + ".migrating"
	removeSQLiteFiles(staging)
	defer removeSQLiteFiles(staging)
	rebuilt, err := connectAuxSQLite(staging, nil)
	if err != nil {
		_ = previous.Close()
		return err
	}
	err = migrateMirrorDB(rebuilt, staging, migs)
	if err == nil {
		if carryErr := carryMirrorRows(previous, rebuilt); carryErr != nil {
			log.Printf("[store] the rebuilt mirror.db at %s starts empty: %v", dbPath, carryErr)
		}
	}
	if err := errors.Join(err, rebuilt.Close(), previous.Close()); err != nil {
		return err
	}
	for _, sidecar := range []string{"-wal", "-shm", "-journal"} {
		_ = os.Remove(dbPath + sidecar)
	}
	return os.Rename(staging, dbPath)
}

func carryMirrorRows(previous, rebuilt *sql.DB) error {
	hadStandingVerdict, err := dbColumnExists(previous, "session_runtime", "standing_verdict")
	if err != nil {
		return fmt.Errorf("inspect previous session_runtime standing_verdict: %w", err)
	}
	tx, err := rebuilt.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := copyTableRows(previous, tx, "mirror_meta", "mirror_meta", ""); err != nil {
		return fmt.Errorf("carry mirror_meta: %w", err)
	}
	for _, spec := range slices.Backward(mirrorTableSpecs) {
		if err := copyTableRows(previous, tx, spec.name, spec.name, ""); err != nil {
			return fmt.Errorf("carry %s: %w", spec.name, err)
		}
	}
	if !hadStandingVerdict {
		if err := backfillStandingVerdicts(tx); err != nil {
			return fmt.Errorf("backfill mirror standing_verdict: %w", err)
		}
	}
	return tx.Commit()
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
	if err := verifyMirrorSchemaParity(db); err != nil {
		return err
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
	hadStandingVerdict, err := dbColumnExists(homeDB, "session_runtime", "standing_verdict")
	if err != nil {
		return fmt.Errorf("inspect legacy session_runtime standing_verdict: %w", err)
	}
	for _, spec := range slices.Backward(mirrorTableSpecs) {
		if err := copyTableRows(homeDB, tx, spec.name, spec.name, spec.legacyWhere); err != nil {
			return fmt.Errorf("export mirror %s: %w", spec.name, err)
		}
	}
	if !hadStandingVerdict {
		if err := backfillStandingVerdicts(tx); err != nil {
			return fmt.Errorf("backfill exported mirror standing_verdict: %w", err)
		}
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
