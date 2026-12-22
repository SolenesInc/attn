package store

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/layouttree"
)

type OutpostRekey struct {
	Sessions         bool
	Asks             bool
	Settings         bool
	GardenDispatches bool
	GardenBeds       bool
	DesktopProfiles  []string
}

var outpostHostTables = []string{
	"recent_locations",
	"file_activity",
	"markdown_annotation_drafts",
	"code_nav_setups",
	"view_drafts",
	"view_sends",
	"repository_choices",
}

var outpostSettingKeyPrefixes = []string{
	"new_session_yolo_",
	"code_review_setup_offer_",
	"new_session_destination_",
}

type outpostRekeyTables struct {
	OutpostRekey
	dispatchesTable string
	bedsTable       string
}

func rekeyOutpostReferences(tx *sql.Tx, from, to, now string) (outpostRekeyTables, error) {
	var moved outpostRekeyTables

	if _, err := tx.Exec(`UPDATE OR IGNORE outpost_outbox SET host = ? WHERE host = ?`, to, from); err != nil {
		return moved, fmt.Errorf("outpost_outbox: %w", err)
	}
	if _, err := tx.Exec(`DELETE FROM outpost_outbox WHERE host = ?`, from); err != nil {
		return moved, fmt.Errorf("outpost_outbox cleanup: %w", err)
	}

	res, err := tx.Exec(`UPDATE sessions SET host = ? WHERE host = ?`, to, from)
	if err != nil {
		return moved, fmt.Errorf("sessions host: %w", err)
	}
	if n, err := res.RowsAffected(); err != nil {
		return moved, fmt.Errorf("sessions host rows: %w", err)
	} else if n > 0 {
		moved.Sessions = true
		if _, err := tx.Exec(`DELETE FROM outpost_outbox WHERE host = ? AND tbl = 'sessions' AND key IN (SELECT id FROM sessions WHERE host = ? AND closed_at != '')`, to, to); err != nil {
			return moved, fmt.Errorf("closed session outbox cleanup: %w", err)
		}
	}
	if _, err := tx.Exec(`UPDATE sessions SET launch_intent = json_set(launch_intent, '$.command.outpost_id', ?) WHERE json_valid(launch_intent) AND json_extract(launch_intent, '$.command.outpost_id') = ?`, to, from); err != nil {
		return moved, fmt.Errorf("sessions launch_intent: %w", err)
	}
	if _, err := tx.Exec(`UPDATE session_launches SET request = json_set(request, '$.spawn.host', ?) WHERE json_valid(request) AND json_extract(request, '$.spawn.host') = ?`, to, from); err != nil {
		return moved, fmt.Errorf("session_launches spawn host: %w", err)
	}
	if _, err := tx.Exec(`UPDATE session_launches SET request = json_set(request, '$.policy.command.outpost_id', ?) WHERE json_valid(request) AND json_extract(request, '$.policy.command.outpost_id') = ?`, to, from); err != nil {
		return moved, fmt.Errorf("session_launches command outpost_id: %w", err)
	}

	for _, table := range []string{"asks", "ask_references", "ask_command_runs"} {
		res, err := tx.Exec(`UPDATE `+table+` SET host = ? WHERE host = ?`, to, from)
		if err != nil {
			return moved, fmt.Errorf("%s: %w", table, err)
		}
		if n, err := res.RowsAffected(); err != nil {
			return moved, fmt.Errorf("%s rows: %w", table, err)
		} else if n > 0 {
			moved.Asks = true
		}
	}

	for _, table := range outpostHostTables {
		if _, err := tx.Exec(`UPDATE OR IGNORE `+table+` SET host = ? WHERE host = ?`, to, from); err != nil {
			return moved, fmt.Errorf("%s: %w", table, err)
		}
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE host = ?`, from); err != nil {
			return moved, fmt.Errorf("%s cleanup: %w", table, err)
		}
	}

	if _, err := tx.Exec(`UPDATE views SET machine_id = ?, folder_version = 0 WHERE machine_id = ?`, to, from); err != nil {
		return moved, fmt.Errorf("views: %w", err)
	}
	if _, err := tx.Exec(`UPDATE OR IGNORE view_started SET machine_id = ? WHERE machine_id = ?`, to, from); err != nil {
		return moved, fmt.Errorf("view_started: %w", err)
	}
	if _, err := tx.Exec(`DELETE FROM view_started WHERE machine_id = ?`, from); err != nil {
		return moved, fmt.Errorf("view_started cleanup: %w", err)
	}
	if _, err := tx.Exec(`UPDATE attachments SET owner_id = profile_id || ':' || ?2 || ':' || substr(owner_id, length(profile_id) + length(?1) + 3) WHERE owner_kind = 'view' AND substr(owner_id, 1, length(profile_id) + length(?1) + 2) = profile_id || ':' || ?1 || ':'`, from, to); err != nil {
		return moved, fmt.Errorf("view attachments: %w", err)
	}

	if _, err := tx.Exec(`UPDATE delegation_operations SET request_json = json_set(request_json, '$.resolved_host', ?) WHERE json_valid(request_json) AND json_extract(request_json, '$.resolved_host') = ?`, to, from); err != nil {
		return moved, fmt.Errorf("delegation_operations: %w", err)
	}
	if err := rekeyOutpostDocKeys(tx, from, to); err != nil {
		return moved, err
	}

	if moved.Settings, err = rekeyOutpostSettingKeys(tx, from, to); err != nil {
		return moved, err
	}
	if err := rekeyOutpostGardenDocuments(tx, from, to, &moved); err != nil {
		return moved, err
	}
	if moved.DesktopProfiles, err = rekeyOutpostMarkdownTiles(tx, from, to, now); err != nil {
		return moved, err
	}
	return moved, nil
}

func rekeyOutpostDocKeys(tx *sql.Tx, from, to string) error {
	fromSuffix := "?host=" + encodeDocKeyComponent(from)
	toSuffix := "?host=" + encodeDocKeyComponent(to)
	for _, target := range []struct{ table, column string }{
		{"live_docs", "path"},
		{"live_doc_ops", "path"},
		{"attndoc_sidecar", "doc_key"},
		{"attndoc_sidecar_ops", "doc_key"},
	} {
		where := `substr(` + target.column + `, 1, 12) = 'attn://file/'
			AND length(` + target.column + `) > 12 + length(?1)
			AND substr(` + target.column + `, length(` + target.column + `) - length(?1) + 1) = ?1`
		if _, err := tx.Exec(`UPDATE OR IGNORE `+target.table+` SET `+target.column+` = substr(`+target.column+`, 1, length(`+target.column+`) - length(?1)) || ?2 WHERE `+where, fromSuffix, toSuffix); err != nil {
			return fmt.Errorf("%s: %w", target.table, err)
		}
		if _, err := tx.Exec(`DELETE FROM `+target.table+` WHERE `+where, fromSuffix); err != nil {
			return fmt.Errorf("%s cleanup: %w", target.table, err)
		}
	}
	return nil
}

func encodeDocKeyComponent(value string) string {
	const hex = "0123456789ABCDEF"
	var out strings.Builder
	for _, b := range []byte(value) {
		if (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9') || strings.ContainsRune("-_.!~*'()", rune(b)) {
			out.WriteByte(b)
			continue
		}
		out.WriteByte('%')
		out.WriteByte(hex[b>>4])
		out.WriteByte(hex[b&15])
	}
	return out.String()
}

func rekeyOutpostSettingKeys(tx *sql.Tx, from, to string) (bool, error) {
	rows, err := tx.Query(`SELECT key FROM settings`)
	if err != nil {
		return false, fmt.Errorf("settings: %w", err)
	}
	moves := map[string]string{}
	for rows.Next() {
		var key string
		if err := rows.Scan(&key); err != nil {
			rows.Close()
			return false, fmt.Errorf("settings scan: %w", err)
		}
		if next, ok := outpostSettingKeyOnMachine(key, from, to); ok {
			moves[key] = next
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return false, fmt.Errorf("settings rows: %w", err)
	}
	if len(moves) == 0 {
		return false, nil
	}
	for key, next := range moves {
		if _, err := tx.Exec(`INSERT OR IGNORE INTO settings (key, value) SELECT ?, value FROM settings WHERE key = ?`, next, key); err != nil {
			return false, fmt.Errorf("settings move %s: %w", key, err)
		}
		if _, err := tx.Exec(`DELETE FROM settings WHERE key = ?`, key); err != nil {
			return false, fmt.Errorf("settings delete %s: %w", key, err)
		}
	}
	return true, nil
}

func outpostSettingKeyOnMachine(key, from, to string) (string, bool) {
	for _, prefix := range outpostSettingKeyPrefixes {
		rest, ok := strings.CutPrefix(key, prefix+from)
		if ok && (rest == "" || strings.HasPrefix(rest, "_")) {
			return prefix + to + rest, true
		}
	}
	return "", false
}

func rekeyOutpostGardenDocuments(tx *sql.Tx, from, to string, moved *outpostRekeyTables) error {
	if _, dispatches, found, err := readCollectionTx(tx, garden.Namespace, garden.CollectionDispatches); err != nil {
		return fmt.Errorf("garden dispatches collection: %w", err)
	} else if found {
		res, err := tx.Exec(`UPDATE `+dispatches+` SET body = json_set(body, '$.machine', ?), rev = rev + 1 WHERE json_extract(body, '$.machine') = ?`, to, from)
		if err != nil {
			return fmt.Errorf("garden dispatches: %w", err)
		}
		if n, err := res.RowsAffected(); err != nil {
			return fmt.Errorf("garden dispatches rows: %w", err)
		} else if n > 0 {
			moved.GardenDispatches = true
			moved.dispatchesTable = dispatches
		}
	}

	_, beds, found, err := readCollectionTx(tx, garden.Namespace, garden.CollectionBeds)
	if err != nil {
		return fmt.Errorf("garden beds collection: %w", err)
	}
	if !found {
		return nil
	}
	res, err := tx.Exec(`UPDATE `+beds+` SET body = json_set(body, '$.repo_paths', (
			SELECT json_group_array(json_set(p.value, '$.machine', CASE WHEN json_extract(p.value, '$.machine') = ? THEN ? ELSE json_extract(p.value, '$.machine') END))
			FROM json_each(body, '$.repo_paths') p
		)), rev = rev + 1
		WHERE json_type(body, '$.repo_paths') = 'array'
		  AND EXISTS (SELECT 1 FROM json_each(body, '$.repo_paths') p WHERE json_extract(p.value, '$.machine') = ?)`, from, to, from)
	if err != nil {
		return fmt.Errorf("garden beds: %w", err)
	}
	if n, err := res.RowsAffected(); err != nil {
		return fmt.Errorf("garden beds rows: %w", err)
	} else if n > 0 {
		moved.GardenBeds = true
		moved.bedsTable = beds
	}
	return nil
}

func rekeyOutpostMarkdownTiles(tx *sql.Tx, from, to, now string) ([]string, error) {
	rows, err := tx.Query(`SELECT id, profile_id, tree_json, active_pane_id, focus_history FROM desktops WHERE instr(tree_json, ?) > 0`, from)
	if err != nil {
		return nil, fmt.Errorf("desktops: %w", err)
	}
	type desktopRow struct{ id, profileID, tree, active, focus string }
	var desktops []desktopRow
	for rows.Next() {
		var d desktopRow
		if err := rows.Scan(&d.id, &d.profileID, &d.tree, &d.active, &d.focus); err != nil {
			rows.Close()
			return nil, fmt.Errorf("desktops scan: %w", err)
		}
		desktops = append(desktops, d)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("desktops rows: %w", err)
	}
	var changedProfiles []string
	for _, d := range desktops {
		decoder := json.NewDecoder(strings.NewReader(d.tree))
		decoder.UseNumber()
		var tree any
		if err := decoder.Decode(&tree); err != nil {
			return nil, fmt.Errorf("desktop %s tree: %w", d.id, err)
		}
		renamed := map[string]string{}
		if !rekeyOutpostMarkdownTilesIn(tree, from, to, renamed) {
			continue
		}
		var encoded bytes.Buffer
		encoder := json.NewEncoder(&encoded)
		encoder.SetEscapeHTML(false)
		if err := encoder.Encode(tree); err != nil {
			return nil, fmt.Errorf("encode desktop %s tree: %w", d.id, err)
		}
		active := d.active
		if next, ok := renamed[active]; ok {
			active = next
		}
		focus := d.focus
		var history []string
		if json.Unmarshal([]byte(d.focus), &history) == nil {
			for i, leaf := range history {
				if next, ok := renamed[leaf]; ok {
					history[i] = next
				}
			}
			next, err := json.Marshal(history)
			if err != nil {
				return nil, fmt.Errorf("encode desktop %s focus: %w", d.id, err)
			}
			focus = string(next)
		}
		if _, err := tx.Exec(`UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ?, revision = revision + 1, updated_at = ? WHERE id = ?`, strings.TrimSuffix(encoded.String(), "\n"), active, focus, now, d.id); err != nil {
			return nil, fmt.Errorf("update desktop %s: %w", d.id, err)
		}
		if d.profileID != "" && !slices.Contains(changedProfiles, d.profileID) {
			changedProfiles = append(changedProfiles, d.profileID)
		}
	}
	return changedProfiles, nil
}

func rekeyOutpostMarkdownTilesIn(node any, from, to string, renamed map[string]string) bool {
	object, ok := node.(map[string]any)
	if !ok {
		return false
	}
	changed := false
	if children, ok := object["children"].([]any); ok {
		for _, child := range children {
			changed = rekeyOutpostMarkdownTilesIn(child, from, to, renamed) || changed
		}
	}
	params, _ := object["tile_params"].(string)
	if object["type"] != "tile" || object["tile_kind"] != "markdown" {
		return changed
	}
	var located struct {
		Host string `json:"host"`
		Path string `json:"path"`
	}
	if json.Unmarshal([]byte(params), &located) != nil || located.Host != from {
		return changed
	}
	located.Host = to
	encoded, err := json.Marshal(located)
	if err != nil {
		return changed
	}
	object["tile_params"] = string(encoded)
	if id, _ := object["tile_id"].(string); id == layouttree.MarkdownTileID(from, located.Path) {
		next := layouttree.MarkdownTileID(to, located.Path)
		object["tile_id"] = next
		renamed[id] = next
	}
	return true
}
