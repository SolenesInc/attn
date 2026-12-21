package store

import (
	"database/sql"
	"fmt"
)

func init() {
	registerMigration(migration{
		version: 1797820455296654,
		desc:    "align outpost self machine id from copied sessions",
		apply:   applyMigration1797820455296654,
	})
}

func applyMigration1797820455296654(tx *sql.Tx) error {
	var self string
	if err := tx.QueryRow(`SELECT id FROM machines WHERE transport = 'self'`).Scan(&self); err != nil {
		return err
	}
	var outposts, ownSessions int
	if err := tx.QueryRow(`SELECT COUNT(*) FROM machines WHERE transport != 'self'`).Scan(&outposts); err != nil {
		return err
	}
	if outposts > 0 {
		return nil
	}
	if err := tx.QueryRow(`SELECT COUNT(*) FROM sessions WHERE copied_from = ''`).Scan(&ownSessions); err != nil {
		return err
	}
	if ownSessions > 0 {
		return nil
	}
	rows, err := tx.Query(`SELECT DISTINCT host FROM sessions WHERE copied_from != '' AND host != ''`)
	if err != nil {
		return err
	}
	var hosts []string
	for rows.Next() {
		var host string
		if err := rows.Scan(&host); err != nil {
			rows.Close()
			return err
		}
		hosts = append(hosts, host)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return err
	}
	if len(hosts) != 1 || hosts[0] == self {
		return nil
	}
	target := hosts[0]
	if _, err := tx.Exec(`UPDATE machines SET id = ? WHERE id = ? AND transport = 'self'`, target, self); err != nil {
		return err
	}
	for _, table := range []string{"asks", "ask_references", "recent_locations", "file_activity", "markdown_annotation_drafts", "code_nav_setups", "view_drafts", "view_sends", "repository_choices"} {
		if _, err := tx.Exec(`UPDATE OR IGNORE `+table+` SET host = ? WHERE host = ?`, target, self); err != nil {
			return fmt.Errorf("%s: %w", table, err)
		}
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE host = ?`, self); err != nil {
			return fmt.Errorf("%s: %w", table, err)
		}
	}
	for _, table := range []string{"views", "view_started"} {
		if _, err := tx.Exec(`UPDATE OR IGNORE `+table+` SET machine_id = ? WHERE machine_id = ?`, target, self); err != nil {
			return fmt.Errorf("%s: %w", table, err)
		}
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE machine_id = ?`, self); err != nil {
			return fmt.Errorf("%s: %w", table, err)
		}
	}
	return nil
}
