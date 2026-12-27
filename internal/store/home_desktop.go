package store

import (
	"database/sql"
	"errors"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/rankkey"
)

func loadDesktopKind(q queryer, desktop *profiles.Desktop) error {
	desktop.Kind = profiles.DesktopKindDesktop
	stored, err := desktopKindsStored(q)
	if err != nil || !stored {
		return err
	}
	return q.QueryRow(`SELECT kind FROM desktops WHERE id = ?`, desktop.ID).Scan(&desktop.Kind)
}

func desktopKindsStored(q queryer) (bool, error) {
	var stored bool
	err := q.QueryRow(`SELECT EXISTS(SELECT 1 FROM pragma_table_info('desktops') WHERE name = 'kind')`).Scan(&stored)
	return stored, err
}

func insertHomeDesktop(tx *sql.Tx, now, profileID string) error {
	if stored, err := desktopKindsStored(tx); err != nil || !stored {
		return err
	}
	var first string
	if err := tx.QueryRow(`SELECT COALESCE(MIN(order_key), '') FROM desktops WHERE profile_id = ?`, profileID).Scan(&first); err != nil {
		return err
	}
	orderKey, err := rankkey.Between("", first)
	if err != nil {
		return err
	}
	if first != "" && orderKey >= first {
		return errors.New("no order key sorts before " + first)
	}
	tree, err := layouttree.EncodeLayout(profiles.HomeTree())
	if err != nil {
		return err
	}
	_, err = tx.Exec(`
		INSERT INTO desktops (id, profile_id, name, kind, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
		VALUES (?, ?, '', 'home', ?, ?, '', 1, ?, ?)`,
		profiles.HomeDesktopID(profileID), profileID, orderKey, tree, now, now)
	return err
}
