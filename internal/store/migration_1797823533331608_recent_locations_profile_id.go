package store

import (
	"database/sql"
	"fmt"
	"strings"
)

func init() {
	registerMigration(migration{
		version: 1797823533331608,
		desc:    "recent locations profile id",
		apply:   applyMigration1797823533331608,
	})
}

func applyMigration1797823533331608(tx *sql.Tx) error {
	cols, err := tableColumns1797823533331608(tx, "recent_locations")
	if err != nil {
		return err
	}
	if _, err := tx.Exec(`
		CREATE TABLE recent_locations_new (
			profile_id TEXT NOT NULL DEFAULT '',
			host TEXT NOT NULL DEFAULT '',
			path TEXT NOT NULL,
			last_seen TEXT NOT NULL,
			use_count INTEGER NOT NULL DEFAULT 1,
			repo_root TEXT,
			PRIMARY KEY (profile_id, host, path)
		)
	`); err != nil {
		return err
	}
	quoted := make([]string, len(cols))
	for i, c := range cols {
		quoted[i] = `"` + strings.ReplaceAll(c, `"`, `""`) + `"`
	}
	colList := strings.Join(quoted, ", ")
	if _, err := tx.Exec(fmt.Sprintf(`INSERT INTO recent_locations_new (%s) SELECT %s FROM recent_locations`, colList, colList)); err != nil {
		return err
	}
	if _, err := tx.Exec(`DROP TABLE recent_locations`); err != nil {
		return err
	}
	if _, err := tx.Exec(`ALTER TABLE recent_locations_new RENAME TO recent_locations`); err != nil {
		return err
	}
	if _, err := tx.Exec(`CREATE TRIGGER machine_required_recent_locations_insert BEFORE INSERT ON recent_locations WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'recent_locations.host must name a machine'); END`); err != nil {
		return err
	}
	if _, err := tx.Exec(`CREATE TRIGGER machine_required_recent_locations_update BEFORE UPDATE ON recent_locations WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'recent_locations.host must name a machine'); END`); err != nil {
		return err
	}

	var selfID string
	_ = tx.QueryRow(`SELECT id FROM machines WHERE transport = 'self' LIMIT 1`).Scan(&selfID)

	if _, err := tx.Exec(`
		INSERT OR IGNORE INTO recent_locations (profile_id, host, path, last_seen, use_count, repo_root)
		SELECT DISTINCT s.profile_id, rl.host, rl.path, rl.last_seen, rl.use_count, rl.repo_root
		FROM recent_locations rl
		JOIN sessions s ON s.profile_id != ''
		  AND (s.directory = rl.path OR (rl.repo_root IS NOT NULL AND rl.repo_root != '' AND s.directory = rl.repo_root))
		  AND (s.host = rl.host OR (s.host = '' AND rl.host = ?))
		WHERE rl.profile_id = ''
	`, selfID); err != nil {
		return err
	}
	if _, err := tx.Exec(`
		DELETE FROM recent_locations
		WHERE profile_id = ''
		  AND EXISTS (
			SELECT 1 FROM recent_locations owned
			WHERE owned.profile_id != ''
			  AND owned.host = recent_locations.host
			  AND owned.path = recent_locations.path
		  )
	`); err != nil {
		return err
	}
	if _, err := tx.Exec(`
		UPDATE OR IGNORE recent_locations
		SET profile_id = (SELECT id FROM profiles WHERE deleted_at = '' LIMIT 1)
		WHERE profile_id = ''
		  AND (SELECT COUNT(*) FROM profiles WHERE deleted_at = '') = 1
	`); err != nil {
		return err
	}
	return nil
}

func tableColumns1797823533331608(tx *sql.Tx, table string) ([]string, error) {
	rows, err := tx.Query(`PRAGMA table_info("` + table + `")`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var cols []string
	for rows.Next() {
		var (
			cid        int
			name       string
			colType    string
			notNull    int
			defaultVal any
			pk         int
		)
		if err := rows.Scan(&cid, &name, &colType, &notNull, &defaultVal, &pk); err != nil {
			return nil, err
		}
		cols = append(cols, name)
	}
	return cols, rows.Err()
}
