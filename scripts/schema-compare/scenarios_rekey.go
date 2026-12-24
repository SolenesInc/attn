package main

import (
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
)

const (
	oldMachine = "old box"
	newMachine = "new-box"
)

func rekeyTileID(machine, path string) string {
	sum := sha256.Sum256([]byte(machine + "\x00" + path))
	return "tile-markdown-" + hex.EncodeToString(sum[:8])
}

func fileTile(kind, id string, params any) string {
	written, _ := json.Marshal(params)
	return `{"type":"tile","tile_id":"` + id + `","tile_kind":"` + kind + `","tile_params":` + string(written) + "}"
}

func pinned(name, from string, run ...string) scenario {
	rows := append([]string{row("machines", "id, name, transport, added_at", oldMachine, "box", "ssh", createdAt)}, run...)
	rows = append(rows, "CREATE TRIGGER pin_paired AFTER UPDATE OF paired_at ON machines WHEN NEW.paired_at != 'paired' BEGIN UPDATE machines SET paired_at = 'paired' WHERE id = NEW.id; END")
	return scenario{name: "pin, " + name, mode: "pin:" + from + ":" + newMachine, setup: then(current, untriggered(rows))}
}

// untriggered writes rows without the triggers that ask which settings belong to the home, which a plain connection
// cannot answer.
func untriggered(rows []string) func(string) error {
	return func(dir string) error {
		db, err := sql.Open("sqlite3", home(dir))
		if err != nil {
			return err
		}
		defer db.Close()
		found, err := db.Query("SELECT name, sql FROM sqlite_master WHERE type = 'trigger' AND instr(sql, 'attn_home_setting') > 0 ORDER BY name")
		if err != nil {
			return err
		}
		var drop, create []string
		for found.Next() {
			var name, created string
			if err := found.Scan(&name, &created); err != nil {
				return errors.Join(err, found.Close())
			}
			drop, create = append(drop, "DROP TRIGGER "+name), append(create, created)
		}
		if err := errors.Join(found.Close(), found.Err()); err != nil {
			return err
		}
		return statements(home(dir), slices.Concat(drop, rows, create)...)
	}
}

func rekeyScenarios() []scenario {
	var hosted []string
	for _, host := range []string{oldMachine, newMachine} {
		hosted = append(hosted,
			row("recent_locations", "profile_id, host, path, last_seen", "p", host, "/both", createdAt),
			row("file_activity", "path, source, last_at, host", "/f", "read", createdAt, host),
			row("markdown_annotation_drafts", "path, annotations_json, generation, updated_at, host", "/n", "[]", 1, createdAt, host),
			row("code_nav_setups", "host, repository, language, session_id", host, "r", "go", "s"),
			row("repository_choices", "identity, host, pinned", "i", host, 0),
			row("outpost_outbox", "host, tbl, key", host, "settings", "theme"),
		)
	}
	hosted = append(hosted,
		row("recent_locations", "profile_id, host, path, last_seen", "p", oldMachine, "/only", createdAt),
	)
	json := func(path string, value string) string {
		return `{"command":{"outpost_id":"` + value + `"},"` + path + `":{"host":"` + value + `"}}`
	}
	sessions := []string{
		row("sessions", "id, user_label, directory, host, launch_intent, closed_at", "open", "a", "/a", oldMachine, json("spawn", oldMachine), ""),
		row("sessions", "id, user_label, directory, host, launch_intent, closed_at", "closed", "b", "/b", oldMachine, "not json", createdAt),
		row("sessions", "id, user_label, directory, host, launch_intent", "other", "c", "/c", "elsewhere", json("spawn", "elsewhere")),
		row("session_launches", "session_id, request, steps, created_at, updated_at", "open", `{"spawn":{"host":"old box"},"policy":{"command":{"outpost_id":"old box"}}}`, "[]", createdAt, createdAt),
		row("session_launches", "session_id, request, steps, created_at, updated_at", "closed", "{", "[]", createdAt, createdAt),
		row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at", "r", "o", `{"resolved_host":"old box"}`, "completed", "", "open", createdAt, createdAt),
	}
	asks := []string{
		row("asks", "id, session_id, address, subject, markdown, base_dir, created_at, host", "a", "s", "x", "y", "z", "/", createdAt, oldMachine),
		row("ask_references", "ask_id, amendment, seq, kind, text, host, path, line", "a", 0, 0, "file", "t", oldMachine, "/p", 1),
		row("ask_command_runs", "ask_id, command, run, session_id, host, state, started_at", "a", 0, 0, "s", oldMachine, "done", createdAt),
	}
	key := func(machine string) string { return "attn://file/dir/n.md?host=" + machine }
	docs := []string{
		row("live_docs", "path, written_rev, written", key("old%20box"), 1, "moved"),
		row("live_docs", "path, written_rev, written", key("new-box"), 2, "kept"),
		row("live_docs", "path, written_rev, written", "attn://file/two?host=old%20box", 1, "only"),
		row("live_docs", "path, written_rev, written", "?host=old%20box", 1, "short"),
		row("live_doc_ops", "path, rev, entry", key("old%20box"), 1, "e"),
		row("attndoc_sidecar", "profile_id, doc_key, updated_at", "p", key("old%20box"), createdAt),
		row("attndoc_sidecar_ops", "profile_id, doc_key, rev, op_id, client_id, ops, created_at", "p", key("old%20box"), 1, "o", "c", "[]", createdAt),
	}
	// Go moves the keys in a map's order, which numbers the rows they leave in the outbox, so each scenario moves one.
	var oneKey []scenario
	for i, key := range []any{"new_session_yolo_old box", "new_session_yolo_old box_codex", "new_session_yolo_old boxer", "code_review_setup_offer_old box_/r", "new_session_destination_old box_x", []byte("new_session_yolo_old box_blob")} {
		oneKey = append(oneKey, pinned(fmt.Sprintf("setting %d", i), oldMachine, row("settings", "key, value", key, "old"), row("settings", "key, value", "theme", "t")))
	}
	oneKey = append(oneKey,
		pinned("a setting the new machine has", oldMachine, row("settings", "key, value", "new_session_destination_old box_x", "old"), row("settings", "key, value", "new_session_destination_new-box_x", "kept")),
		pinned("a setting without a value", oldMachine, row("settings", "key, value", "new_session_yolo_old box", nil)),
	)
	settings := []string{row("settings", "key, value", "new_session_yolo_old box", "v")}
	dispatches := declared(31, "core/garden", "dispatches", "[]", "[]")
	beds := declared(32, "core/garden", "beds", "[]", "[]")
	garden := slices.Concat(dispatches, beds,
		documents(31, "d1", `{"machine":"old box","n":1.50}`, "d2", `{"machine":"elsewhere"}`, "d3", `{}`),
		documents(32,
			"b1", `{"repo_paths":[{"machine":"old box","path":"/a"},{"machine":"elsewhere","path":"/b"},{"path":"/c"}],"t":"x"}`,
			"b2", `{"repo_paths":[{"machine":"elsewhere"}]}`,
			"b3", `{"repo_paths":"old box"}`,
			"b4", `{}`),
	)
	here := rekeyTileID(oldMachine, "/notes/<a>&.md")
	tree := split("s", "vertical", "0.50",
		fileTile("markdown", here, `{"host":"old box","path":"/notes/<a>&.md"}`),
		split("t", "horizontal", "1e-1",
			fileTile("video", "clip", `{"Path":"/v.mp4","HOST":"old box","extra":1}`),
			split("u", "vertical", "0.5",
				fileTile("markdown", "kept", `{"host":"elsewhere","path":"old box"}`),
				split("v", "vertical", "0.5",
					fileTile("browser", "web", `{"host":"old box"}`),
					split("w", "vertical", "0.5", fileTile("markdown", "wrong", `{"host":"old box","path":5}`), fileTile("markdown", "bare", "old box"))))))
	desktop := func(id, profile, order, tree, active, focus string) string {
		return row("desktops", "id, profile_id, order_key, tree_json, active_pane_id, focus_history, created_at, updated_at", id, profile, order, tree, active, focus, createdAt, updatedAt)
	}
	desktops := []string{
		desktop("d1", "p", "a", tree, here, `["`+here+`","clip",null,"`+here+`"]`),
		desktop("d2", "p", "b", fileTile("markdown", "x", `{"host":"old box"}`)+" trailing", "x", "not json"),
		desktop("d3", "q", "c", fileTile("markdown", "x", `{"host":"old box","path":null}`), here, "null"),
		desktop("d4", "", "d", fileTile("video", "x", `{"host":"old box","host":"elsewhere"}`), "", "[1]"),
		desktop("d5", "r", "e", pane("old box"), "old box", `["old box"]`),
	}
	damaged := []string{desktop("d9", "p", "z", "old box {", "", "[]")}
	return append(oneKey, []scenario{
		pinned("nothing to move", oldMachine),
		pinned("hosted rows on both", oldMachine, hosted...),
		pinned("sessions and launches", oldMachine, slices.Concat(sessions, hosted)...),
		pinned("asks", oldMachine, asks...),
		pinned("document keys", oldMachine, docs...),
		pinned("garden", oldMachine, garden...),
		pinned("dispatches without beds", oldMachine, slices.Concat(dispatches, documents(31, "d1", `{"machine":"old box"}`))...),
		pinned("a damaged dispatch", oldMachine, slices.Concat(dispatches, documents(31, "d1", `{`))...),
		pinned("bad bed fields", oldMachine, declared(32, "core/garden", "beds", "1", "[]")...),
		pinned("tiles", oldMachine, desktops...),
		pinned("a damaged desktop", oldMachine, slices.Concat(asks, desktops, damaged)...),
		pinned("everything", oldMachine, slices.Concat(sessions, hosted, asks, docs, settings, garden, desktops)...),
	}...)
}
