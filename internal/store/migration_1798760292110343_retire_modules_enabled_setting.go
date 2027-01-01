package store

import (
	"database/sql"
	"strings"

	"github.com/victorarias/attn/internal/rankkey"
)

func init() {
	registerMigration(migration{
		version: 1798760292110343,
		desc:    "retire modules enabled setting",
		apply:   applyMigration1798760292110343,
	})
}

func applyMigration1798760292110343(tx *sql.Tx) error {
	var raw string
	err := tx.QueryRow(`SELECT value FROM settings WHERE key = 'modules_enabled'`).Scan(&raw)
	if err != nil && err != sql.ErrNoRows {
		return err
	}
	modulesWasOn := false
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "true", "1", "yes", "on":
		modulesWasOn = true
	}

	if !modulesWasOn {
		profileIDs, err := queryColumn[string](tx, `SELECT id FROM profiles WHERE deleted_at = '' ORDER BY id`)
		if err != nil {
			return err
		}
		for _, profileID := range profileIDs {
			var homeID, homeOrder string
			err := tx.QueryRow(
				`SELECT id, order_key FROM desktops WHERE profile_id = ? AND kind = 'home'`,
				profileID,
			).Scan(&homeID, &homeOrder)
			if err == sql.ErrNoRows {
				continue
			}
			if err != nil {
				return err
			}
			type deskRow struct{ id, order string }
			rows, err := tx.Query(
				`SELECT id, order_key FROM desktops WHERE profile_id = ? AND kind != 'home' ORDER BY order_key, id`,
				profileID,
			)
			if err != nil {
				return err
			}
			var ordinary []deskRow
			for rows.Next() {
				var r deskRow
				if err := rows.Scan(&r.id, &r.order); err != nil {
					rows.Close()
					return err
				}
				ordinary = append(ordinary, r)
			}
			if err := rows.Close(); err != nil {
				return err
			}
			if err := rows.Err(); err != nil {
				return err
			}
			if len(ordinary) == 0 || homeOrder < ordinary[0].order {
				continue
			}
			if key, err := rankkey.Between("", ordinary[0].order); err == nil && key < ordinary[0].order {
				if _, err := tx.Exec(`UPDATE desktops SET order_key = ? WHERE id = ?`, key, homeID); err != nil {
					return err
				}
				continue
			}
			seeds := rankkey.Seed(1 + len(ordinary))
			if _, err := tx.Exec(`UPDATE desktops SET order_key = ? WHERE id = ?`, seeds[0], homeID); err != nil {
				return err
			}
			for i, d := range ordinary {
				if _, err := tx.Exec(`UPDATE desktops SET order_key = ? WHERE id = ?`, seeds[i+1], d.id); err != nil {
					return err
				}
			}
		}
	}

	if _, err := tx.Exec(`DELETE FROM settings WHERE key = 'modules_enabled'`); err != nil {
		return err
	}
	return nil
}
