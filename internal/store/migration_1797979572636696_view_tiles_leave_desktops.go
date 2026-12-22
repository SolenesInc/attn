package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"slices"

	"github.com/victorarias/attn/internal/layouttree"
)

func init() {
	registerMigration(migration{
		version: 1797979572636696,
		desc:    "view tiles leave desktops",
		apply:   applyMigration1797979572636696,
	})
}

func applyMigration1797979572636696(tx *sql.Tx) error {
	rows, err := tx.Query(`SELECT id, tree_json, active_pane_id, focus_history FROM desktops WHERE instr(tree_json, '\"view\"') > 0`)
	if err != nil {
		return err
	}
	type desktop struct{ id, tree, active, focus string }
	var desktops []desktop
	for rows.Next() {
		var d desktop
		if err := rows.Scan(&d.id, &d.tree, &d.active, &d.focus); err != nil {
			rows.Close()
			return err
		}
		desktops = append(desktops, d)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return err
	}
	for _, d := range desktops {
		before, err := layouttree.DecodeLayout(d.tree)
		if err != nil {
			return fmt.Errorf("desktop %s tree: %w", d.id, err)
		}
		var history []string
		if err := json.Unmarshal([]byte(d.focus), &history); err != nil {
			return fmt.Errorf("desktop %s focus history: %w", d.id, err)
		}
		after, renamed := withoutViewTiles1797979572636696(before)
		if len(renamed) == 0 {
			continue
		}
		live := map[string]bool{}
		for _, id := range layouttree.LeafIDs(after) {
			live[id] = true
		}
		kept := []string{}
		for _, id := range history {
			if to, was := renamed[id]; was {
				id = to
			}
			if live[id] && !slices.Contains(kept, id) {
				kept = append(kept, id)
			}
		}
		active := d.active
		if to, was := renamed[active]; was {
			if active = to; !live[active] {
				active = layouttree.NextInPosition(before, d.active, live, kept)
			}
		}
		tree := ""
		if !layouttree.LayoutEmpty(after) {
			if tree, err = layouttree.EncodeLayout(after); err != nil {
				return err
			}
		}
		focus, err := json.Marshal(kept)
		if err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ? WHERE id = ?`, tree, active, string(focus), d.id); err != nil {
			return err
		}
	}
	return nil
}

var moduleScreensInPlaceOfViews1797979572636696 = map[string]layouttree.TileLeaf{
	"attn":          {TileID: "tile-module-about-attn", TileKind: "module", TileParams: `{"module":"about","screen":"attn"}`},
	"sessions":      {TileID: "tile-module-sessions-home", TileKind: "module", TileParams: `{"module":"sessions","screen":"home"}`},
	"pull-requests": {TileID: "tile-module-pull-requests-pull-requests", TileKind: "module", TileParams: `{"module":"pull-requests","screen":"pull-requests"}`},
}

func withoutViewTiles1797979572636696(tree layouttree.Node) (layouttree.Node, map[string]string) {
	renamed := map[string]string{}
	for _, tile := range layouttree.TileLeaves(tree) {
		var shown struct {
			View string `json:"view"`
		}
		if tile.TileKind != "markdown" || json.Unmarshal([]byte(tile.TileParams), &shown) != nil || shown.View == "" {
			continue
		}
		screen, builtIn := moduleScreensInPlaceOfViews1797979572636696[shown.View]
		renamed[tile.TileID] = screen.TileID
		if builtIn && !layouttree.HasTile(tree, screen.TileID) {
			tree, _ = layouttree.ReplaceTile(tree, tile.TileID, screen)
		} else {
			tree, _ = layouttree.Remove(tree, tile.TileID)
		}
	}
	return tree, renamed
}
