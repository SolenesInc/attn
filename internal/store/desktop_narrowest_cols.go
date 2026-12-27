package store

import (
	"github.com/victorarias/attn/internal/profiles"
)

func loadDesktopNarrowestCols(q queryer, desktop *profiles.Desktop) error {
	stored, err := desktopNarrowestColsStored(q)
	if err != nil || !stored {
		return err
	}
	return q.QueryRow(`SELECT narrowest_cols FROM desktops WHERE id = ?`, desktop.ID).Scan(&desktop.NarrowestCols)
}

func desktopNarrowestColsStored(q queryer) (bool, error) {
	var stored bool
	err := q.QueryRow(`SELECT EXISTS(SELECT 1 FROM pragma_table_info('desktops') WHERE name = 'narrowest_cols')`).Scan(&stored)
	return stored, err
}
