package store

import (
	"database/sql"

	"github.com/victorarias/attn/internal/profiles"
)

func (s *Store) SetDesktopNarrowestCols(id string, cols int) (profiles.Desktop, error) {
	if cols < 0 {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeInvalid, "narrowest width %d for desktop %s is negative; send a width in cols, or 0 to follow the home's narrowest_tile_cols", cols, id)
	}
	return s.editDesktopRow(id, func(tx *sql.Tx, desktop *profiles.Desktop) error {
		desktop.NarrowestCols = cols
		_, err := tx.Exec(`UPDATE desktops SET narrowest_cols = ? WHERE id = ?`, cols, desktop.ID)
		return err
	})
}

func loadDesktopNarrowestCols(q queryer, desktop *profiles.Desktop) error {
	stored, err := desktopNarrowestColsStored(q)
	if err != nil || !stored {
		return err
	}
	return q.QueryRow(`SELECT narrowest_cols FROM desktops WHERE id = ?`, desktop.ID).Scan(&desktop.NarrowestCols)
}

func loadProfileNarrowestCols(q queryer, profileID string, desktops []profiles.Desktop) error {
	stored, err := desktopNarrowestColsStored(q)
	if err != nil || !stored {
		return err
	}
	rows, err := q.Query(`SELECT id, narrowest_cols FROM desktops WHERE profile_id = ? AND narrowest_cols != 0`, profileID)
	if err != nil {
		return err
	}
	defer rows.Close()
	own := map[string]int{}
	for rows.Next() {
		var id string
		var cols int
		if err := rows.Scan(&id, &cols); err != nil {
			return err
		}
		own[id] = cols
	}
	for i := range desktops {
		desktops[i].NarrowestCols = own[desktops[i].ID]
	}
	return rows.Err()
}

// desktopNarrowestColsStored is false on a database before the migration that gave desktops their own narrowest width.
func desktopNarrowestColsStored(q queryer) (bool, error) {
	var stored bool
	err := q.QueryRow(`SELECT EXISTS(SELECT 1 FROM pragma_table_info('desktops') WHERE name = 'narrowest_cols')`).Scan(&stored)
	return stored, err
}
