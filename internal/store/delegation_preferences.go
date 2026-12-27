package store

import (
	"database/sql"
)

func applyMigration153(tx *sql.Tx) error {
	if _, err := tx.Exec(`CREATE TABLE IF NOT EXISTS delegation_preference_revisions (
	revision INTEGER PRIMARY KEY,
	parent INTEGER,
	restores INTEGER,
	config TEXT NOT NULL,
	origin TEXT NOT NULL DEFAULT '',
	message TEXT NOT NULL DEFAULT '',
	created_at TEXT NOT NULL
)`); err != nil {
		return err
	}
	carried, err := tableExists(tx, "delegation_preferences")
	if err != nil || !carried {
		return err
	}
	_, err = tx.Exec(`
INSERT INTO delegation_preference_revisions (revision, config, created_at)
SELECT MAX(1, COALESCE(CASE WHEN json_valid(config) THEN json_extract(config, '$.revision') END, 1)),
	config, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
FROM delegation_preferences WHERE id = 1;
DROP TABLE delegation_preferences;`)
	return err
}
