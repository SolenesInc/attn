package store

import (
	"database/sql"
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

func TestPinOutpostRekeyMovesEveryMachineReference(t *testing.T) {
	s, _ := openProfileStore(t)
	home, homeDesk := mustCreateProfile(t, s, "Home")
	nowAt := time.Now().UTC().Truncate(time.Second)
	now := nowAt.Format(time.RFC3339)

	oldOutpost, err := s.AddOutpost("box", "user@box")
	if err != nil {
		t.Fatal(err)
	}
	otherOutpost, err := s.AddOutpost("other", "user@other")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.PinOutpost(oldOutpost.ID, oldOutpost.ID, "hk-old", "d-old"); err != nil {
		t.Fatal(err)
	}
	if _, err := s.PinOutpost(otherOutpost.ID, otherOutpost.ID, "hk-other", "d-other"); err != nil {
		t.Fatal(err)
	}

	if _, err := s.DefineDocumentCollection(garden.DispatchesSchema(), nowAt); err != nil {
		t.Fatal(err)
	}
	if _, err := s.DefineDocumentCollection(garden.BedsSchema(), nowAt); err != nil {
		t.Fatal(err)
	}

	nonMachineHostTables := map[string]string{
		"automation_review_request_edges": "GitHub hostname",
		"github_hosts":                    "GitHub hostname",
		"prs":                             "GitHub hostname",
	}

	mustExec := func(query string, args ...any) {
		t.Helper()
		if _, err := s.home.db.Exec(query, args...); err != nil {
			t.Fatalf("exec %q: %v", query, err)
		}
	}

	seedForHost := func(host, tag string) {
		openSess := "sess-open-" + tag
		closedSess := "sess-closed-" + tag
		askID := "ask-" + tag
		docKey := "attn://file/%2Fsrv%2Fapp%2Fnotes.md?host=" + encodeDocKeyComponent(host)
		sidecarKey := "attn://file/%2Fsrv%2Fapp%2Fspec.attndoc?host=" + encodeDocKeyComponent(host)
		mustExec(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES (?, ?, '/srv/app', 'shell', ?, ?, '')`, openSess, "Open "+tag, home.ID, host)
		mustExec(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at, close_reason) VALUES (?, ?, '/srv/old', 'shell', ?, ?, ?, 'done')`, closedSess, "Closed "+tag, home.ID, host, now)
		mustExec(`INSERT INTO session_launches (session_id, request, steps, created_at, updated_at) VALUES (?, ?, '[]', ?, ?)`,
			openSess, `{"spawn":{"cmd":"spawn_session","id":"`+openSess+`","host":"`+host+`","cwd":"/srv/app"},"policy":{}}`, now, now)
		mustExec(`INSERT INTO outpost_outbox (host, tbl, key) VALUES (?, 'sessions', ?) ON CONFLICT(host, tbl, key) DO NOTHING`, host, openSess)
		mustExec(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at) VALUES (?, ?, ?, 'Q', 'M', '/srv/app', ?, ?)`, askID, openSess, who.ToSession(protocol.SessionID(openSess)).String(), host, now)
		mustExec(`INSERT INTO ask_references (ask_id, amendment, seq, kind, text, host, path, line) VALUES (?, 0, 1, 'file', 'a.go', ?, '/srv/app/a.go', 1)`, askID, host)
		mustExec(`INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at) VALUES (?, 0, 1, ?, ?, 'done', ?)`, askID, openSess, host, now)
		mustExec(`INSERT INTO recent_locations (profile_id, host, path, last_seen, use_count) VALUES (?, ?, '/srv/app', ?, 2)`, home.ID, host, now)
		mustExec(`INSERT INTO file_activity (profile_id, host, path, source, last_at, count, use_score) VALUES (?, ?, '/srv/app/a.go', 'opened', ?, 1, 1.0)`, home.ID, host, now)
		mustExec(`INSERT INTO markdown_annotation_drafts (host, path, annotations_json, generation, updated_at) VALUES (?, '/srv/app/README.md', '[]', 1, ?)`, host, now)
		mustExec(`INSERT INTO code_nav_setups (host, repository, language, session_id) VALUES (?, '/srv/app', 'go', ?)`, host, openSess)
		mustExec(`INSERT INTO view_drafts (profile_id, host, path, row, part, answer_json) VALUES (?, ?, '/srv/app/view.md', 'r1', 'p1', '{}')`, home.ID, host)
		mustExec(`INSERT INTO view_sends (profile_id, host, path, sent_at, responses, told) VALUES (?, ?, '/srv/app/view.md', ?, '{}', 1)`, home.ID, host, now)
		mustExec(`INSERT INTO repository_choices (identity, host, pinned, default_clone) VALUES (?, ?, 1, '/srv/app')`, "repo-"+tag, host)
		mustExec(`INSERT INTO views (profile_id, name, version, machine_id, folder, folder_version) VALUES (?, ?, 1, ?, '/srv/view', 1)`, home.ID, "view-"+tag, host)
		mustExec(`INSERT INTO view_started (profile_id, view, machine_id, line, script_sha256, started_at) VALUES (?, ?, ?, 'echo 1', 'sha', ?)`, home.ID, "view-"+tag, host, now)
		mustExec(`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES (?, ?, 'view', ?, 'pic.png', 'ready')`, "att-"+tag, home.ID, home.ID+":"+host+":/srv/app/view.md")
		mustExec(`INSERT INTO live_docs (path, written_rev, written) VALUES (?, 1, 'hello')`, docKey)
		mustExec(`INSERT INTO live_doc_ops (path, rev, entry) VALUES (?, 1, '{}')`, docKey)
		mustExec(`INSERT INTO attndoc_sidecar (profile_id, doc_key, rev, state, updated_at) VALUES (?, ?, 1, '{}', ?)`, home.ID, sidecarKey, now)
		mustExec(`INSERT INTO attndoc_sidecar_ops (profile_id, doc_key, rev, op_id, client_id, ops, created_at) VALUES (?, ?, 1, 'op1', 'c1', '[]', ?)`, home.ID, sidecarKey, now)
	}

	seedForHost(oldOutpost.ID, "old")
	seedForHost(otherOutpost.ID, "other")

	cmdSess := protocol.SessionID("sess-cmd-old")
	mustExec(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, launch_intent, command_terminal, closed_at) VALUES (?, 'Connect', '~', 'shell', ?, ?, ?, 1, '')`,
		cmdSess, home.ID, s.MachineID(), `{"command":{"argv":["ssh"],"outpost_id":"`+oldOutpost.ID+`"}}`)
	mustExec(`INSERT INTO session_launches (session_id, request, steps, created_at, updated_at) VALUES (?, ?, '[]', ?, ?)`,
		cmdSess, `{"spawn":{"cmd":"spawn_session","id":"sess-cmd-old","cwd":"~"},"policy":{"command":{"argv":["ssh"],"outpost_id":"`+oldOutpost.ID+`"}}}`, now, now)
	mustExec(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, profile_id, created_at, updated_at) VALUES ('req-old', 'op-old', ?, 'done', 'done', 'sess-open-old', ?, ?, ?)`,
		`{"resolved_host":"`+oldOutpost.ID+`","profile_id":"`+home.ID+`"}`, home.ID, now, now)

	s.SetSetting("new_session_yolo_"+oldOutpost.ID, "true")
	s.SetSetting("code_review_setup_offer_"+oldOutpost.ID+"_/srv/app", "off")
	s.SetSetting("new_session_destination_"+oldOutpost.ID+"_/srv/app", "new_worktree")
	s.SetSetting("new_session_yolo_"+otherOutpost.ID, "false")

	dispatchesSchema, _, err := s.DocumentCollection(garden.Namespace, garden.CollectionDispatches)
	if err != nil {
		t.Fatal(err)
	}
	bedsSchema, _, err := s.DocumentCollection(garden.Namespace, garden.CollectionBeds)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.PutDocument(*dispatchesSchema, "disp-old", []byte(`{"session_id":"sess-open-old","crown":"s-1","machine":"`+oldOutpost.ID+`"}`), nowAt, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := s.PutDocument(*bedsSchema, "b-1", []byte(`{"id":"b-1","profile_id":"`+home.ID+`","name":"Work","slug":"work","repo_paths":[{"path":"/srv/app","machine":"`+oldOutpost.ID+`"},{"path":"/srv/other","machine":"`+otherOutpost.ID+`"}]}`), nowAt, nil); err != nil {
		t.Fatal(err)
	}

	var dispatchesMemo, bedsMemo DocumentsMemo[[]docstore.Document]
	loadDocs := func(schema docstore.CollectionSchema, memo *DocumentsMemo[[]docstore.Document]) []docstore.Document {
		t.Helper()
		docs, err := RememberDocuments(s, memo, schema, func() ([]docstore.Document, error) {
			return s.ReadAllDocuments(schema)
		}, nil)
		if err != nil {
			t.Fatalf("RememberDocuments(%s/%s): %v", schema.Namespace, schema.Collection, err)
		}
		return docs
	}
	if docs := loadDocs(*dispatchesSchema, &dispatchesMemo); len(docs) != 1 || !strings.Contains(string(docs[0].Body), oldOutpost.ID) {
		t.Fatalf("pre-rekey dispatches memo = %+v, want %s", docs, oldOutpost.ID)
	}
	if docs := loadDocs(*bedsSchema, &bedsMemo); len(docs) != 1 || !strings.Contains(string(docs[0].Body), oldOutpost.ID) {
		t.Fatalf("pre-rekey beds memo = %+v, want %s", docs, oldOutpost.ID)
	}

	oldTileID := layouttree.MarkdownTileID(oldOutpost.ID, "/srv/app/plan.md")
	otherTileID := layouttree.MarkdownTileID(otherOutpost.ID, "/srv/other/plan.md")
	splitTree := map[string]any{
		"type":      "split",
		"split_id":  "split-1",
		"direction": "horizontal",
		"ratio":     0.5,
		"children": []any{
			map[string]any{
				"type":        "tile",
				"tile_id":     oldTileID,
				"tile_kind":   "markdown",
				"tile_params": `{"host":"` + oldOutpost.ID + `","path":"/srv/app/plan.md"}`,
			},
			map[string]any{
				"type":      "split",
				"split_id":  "split-2",
				"direction": "vertical",
				"ratio":     0.5,
				"children": []any{
					map[string]any{
						"type":        "tile",
						"tile_id":     "tile-custom-doc",
						"tile_kind":   "markdown",
						"tile_params": `{"host":"` + oldOutpost.ID + `","path":"/srv/app/custom.md"}`,
					},
					map[string]any{
						"type":        "tile",
						"tile_id":     otherTileID,
						"tile_kind":   "markdown",
						"tile_params": `{"host":"` + otherOutpost.ID + `","path":"/srv/other/plan.md"}`,
					},
				},
			},
		},
	}
	treeJSON, err := json.Marshal(splitTree)
	if err != nil {
		t.Fatal(err)
	}
	focusJSON, err := json.Marshal([]string{oldTileID, "tile-custom-doc", otherTileID})
	if err != nil {
		t.Fatal(err)
	}
	mustExec(`UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ? WHERE id = ?`, string(treeJSON), oldTileID, string(focusJSON), homeDesk.ID)

	if before := s.Get("sess-open-old"); before == nil || protocol.Deref(before.Host) != oldOutpost.ID {
		t.Fatalf("pre-rekey Get(sess-open-old) = %+v, want host %s", before, oldOutpost.ID)
	}

	if err := s.ClearOutpostPins(oldOutpost.ID); err != nil {
		t.Fatal(err)
	}
	newID := "outpost-rebuilt-machine-id"
	if _, err := s.PinOutpost(oldOutpost.ID, newID, "hk-new", "d-new"); err != nil {
		t.Fatalf("PinOutpost rekey: %v", err)
	}

	if after := s.Get("sess-open-old"); after == nil || protocol.Deref(after.Host) != newID {
		t.Fatalf("post-rekey Get(sess-open-old) = %+v, want host %s", after, newID)
	}
	var closedOutbox int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM outpost_outbox WHERE host = ? AND tbl = 'sessions' AND key = 'sess-closed-old'`, newID).Scan(&closedOutbox); err != nil {
		t.Fatal(err)
	}
	if closedOutbox != 0 {
		t.Fatalf("closed session queued in outpost_outbox after rekey: %d", closedOutbox)
	}

	rows, err := s.home.db.Query(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name`)
	if err != nil {
		t.Fatal(err)
	}
	var tables []string
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			rows.Close()
			t.Fatal(err)
		}
		tables = append(tables, name)
	}
	rows.Close()

	checkedMachineCols := 0
	for _, table := range tables {
		if _, skip := nonMachineHostTables[table]; skip {
			continue
		}
		cols := rekeyTestTableColumns(t, s.home.db, table)
		for _, col := range []string{"host", "machine_id"} {
			if !cols[col] {
				continue
			}
			checkedMachineCols++
			var oldCount, newCount, otherCount int
			if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM "`+table+`" WHERE `+col+` = ?`, oldOutpost.ID).Scan(&oldCount); err != nil {
				t.Fatalf("count old %s.%s: %v", table, col, err)
			}
			if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM "`+table+`" WHERE `+col+` = ?`, newID).Scan(&newCount); err != nil {
				t.Fatalf("count new %s.%s: %v", table, col, err)
			}
			if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM "`+table+`" WHERE `+col+` = ?`, otherOutpost.ID).Scan(&otherCount); err != nil {
				t.Fatalf("count other %s.%s: %v", table, col, err)
			}
			if oldCount != 0 || newCount == 0 || otherCount == 0 {
				t.Errorf("%s.%s counts after rekey: old=%d new=%d other=%d (want old=0, new>0, other>0)", table, col, oldCount, newCount, otherCount)
			}
		}
	}
	if checkedMachineCols < 13 {
		t.Fatalf("checked only %d host/machine_id columns, expected at least 13", checkedMachineCols)
	}

	var rekeyedFolderVersion, otherFolderVersion int
	if err := s.home.db.QueryRow(`SELECT folder_version FROM views WHERE profile_id = ? AND name = 'view-old'`, home.ID).Scan(&rekeyedFolderVersion); err != nil {
		t.Fatal(err)
	}
	if err := s.home.db.QueryRow(`SELECT folder_version FROM views WHERE profile_id = ? AND name = 'view-other'`, home.ID).Scan(&otherFolderVersion); err != nil {
		t.Fatal(err)
	}
	if rekeyedFolderVersion != 0 || otherFolderVersion != 1 {
		t.Fatalf("views folder_version after rekey: rekeyed=%d (want 0), other=%d (want 1)", rekeyedFolderVersion, otherFolderVersion)
	}

	if intent, ok := s.LaunchIntent(cmdSess); !ok || intent.Command == nil || intent.Command.OutpostID != newID {
		t.Fatalf("command session launch_intent = %+v (ok=%v), want outpost_id=%s", intent, ok, newID)
	}
	var launchSpawnHost, launchCmdOutpost string
	if err := s.home.db.QueryRow(`SELECT json_extract(request, '$.spawn.host') FROM session_launches WHERE session_id = 'sess-open-old'`).Scan(&launchSpawnHost); err != nil {
		t.Fatal(err)
	}
	if err := s.home.db.QueryRow(`SELECT json_extract(request, '$.policy.command.outpost_id') FROM session_launches WHERE session_id = ?`, cmdSess).Scan(&launchCmdOutpost); err != nil {
		t.Fatal(err)
	}
	if launchSpawnHost != newID || launchCmdOutpost != newID {
		t.Fatalf("session_launches after rekey: spawn.host=%q command.outpost_id=%q, want %q", launchSpawnHost, launchCmdOutpost, newID)
	}

	for _, check := range []struct{ table, column, prefix string }{
		{"live_docs", "path", "attn://file/%2Fsrv%2Fapp%2Fnotes.md?host="},
		{"live_doc_ops", "path", "attn://file/%2Fsrv%2Fapp%2Fnotes.md?host="},
		{"attndoc_sidecar", "doc_key", "attn://file/%2Fsrv%2Fapp%2Fspec.attndoc?host="},
		{"attndoc_sidecar_ops", "doc_key", "attn://file/%2Fsrv%2Fapp%2Fspec.attndoc?host="},
	} {
		var oldCount, newCount, otherCount int
		_ = s.home.db.QueryRow(`SELECT COUNT(*) FROM `+check.table+` WHERE `+check.column+` = ?`, check.prefix+encodeDocKeyComponent(oldOutpost.ID)).Scan(&oldCount)
		_ = s.home.db.QueryRow(`SELECT COUNT(*) FROM `+check.table+` WHERE `+check.column+` = ?`, check.prefix+encodeDocKeyComponent(newID)).Scan(&newCount)
		_ = s.home.db.QueryRow(`SELECT COUNT(*) FROM `+check.table+` WHERE `+check.column+` = ?`, check.prefix+encodeDocKeyComponent(otherOutpost.ID)).Scan(&otherCount)
		if oldCount != 0 || newCount != 1 || otherCount != 1 {
			t.Errorf("%s.%s after rekey: old=%d new=%d other=%d (want 0/1/1)", check.table, check.column, oldCount, newCount, otherCount)
		}
	}

	var ownerID string
	if err := s.home.db.QueryRow(`SELECT owner_id FROM attachments WHERE attachment_id = 'att-old'`).Scan(&ownerID); err != nil {
		t.Fatal(err)
	}
	if want := home.ID + ":" + newID + ":/srv/app/view.md"; ownerID != want {
		t.Fatalf("view attachment owner_id = %q, want %q", ownerID, want)
	}
	var resolvedHost string
	if err := s.home.db.QueryRow(`SELECT json_extract(request_json, '$.resolved_host') FROM delegation_operations WHERE operation_id = 'op-old'`).Scan(&resolvedHost); err != nil {
		t.Fatal(err)
	}
	if resolvedHost != newID {
		t.Fatalf("delegation resolved_host = %q, want %q", resolvedHost, newID)
	}

	if got := s.GetSetting("new_session_yolo_" + newID); got != "true" {
		t.Fatalf("new_session_yolo_%s = %q, want true", newID, got)
	}
	if got := s.GetSetting("new_session_yolo_" + oldOutpost.ID); got != "" {
		t.Fatalf("old new_session_yolo_%s still set = %q", oldOutpost.ID, got)
	}
	if got := s.GetSetting("code_review_setup_offer_" + newID + "_/srv/app"); got != "off" {
		t.Fatalf("code_review_setup_offer = %q, want off", got)
	}
	if got := s.GetSetting("new_session_destination_" + newID + "_/srv/app"); got != "new_worktree" {
		t.Fatalf("new_session_destination = %q, want new_worktree", got)
	}
	if got := s.GetSetting("new_session_yolo_" + otherOutpost.ID); got != "false" {
		t.Fatalf("other outpost setting changed = %q, want false", got)
	}

	dispDocs := loadDocs(*dispatchesSchema, &dispatchesMemo)
	if len(dispDocs) != 1 || !strings.Contains(string(dispDocs[0].Body), newID) || strings.Contains(string(dispDocs[0].Body), oldOutpost.ID) {
		t.Fatalf("dispatches memo after rekey = %+v, want %s", dispDocs, newID)
	}
	bedDocs := loadDocs(*bedsSchema, &bedsMemo)
	if len(bedDocs) != 1 {
		t.Fatalf("beds memo len = %d, want 1", len(bedDocs))
	}
	bed, err := garden.DecodeBed(bedDocs[0].Body)
	if err != nil {
		t.Fatal(err)
	}
	if len(bed.Paths) != 2 || bed.Paths[0].Machine != newID || bed.Paths[1].Machine != otherOutpost.ID {
		t.Fatalf("bed repo_paths after rekey = %+v, want [%s, %s]", bed.Paths, newID, otherOutpost.ID)
	}

	desk, err := s.GetDesktop(homeDesk.ID)
	if err != nil {
		t.Fatal(err)
	}
	wantTileID := layouttree.MarkdownTileID(newID, "/srv/app/plan.md")
	if desk.ActivePaneID != wantTileID || len(desk.FocusHistory) != 3 || desk.FocusHistory[0] != wantTileID || desk.FocusHistory[1] != "tile-custom-doc" || desk.FocusHistory[2] != otherTileID {
		t.Fatalf("desktop focus after rekey: active=%q history=%v, want active=%q history=[%q tile-custom-doc %q]", desk.ActivePaneID, desk.FocusHistory, wantTileID, wantTileID, otherTileID)
	}
	tiles := map[string]string{}
	for _, tile := range layouttree.TileLeaves(desk.Tree) {
		tiles[tile.TileID] = tile.TileParams
	}
	if tiles[wantTileID] != `{"host":"`+newID+`","path":"/srv/app/plan.md"}` {
		t.Fatalf("hashed markdown tile after rekey = %q", tiles[wantTileID])
	}
	if tiles["tile-custom-doc"] != `{"host":"`+newID+`","path":"/srv/app/custom.md"}` {
		t.Fatalf("nested custom markdown tile after rekey = %q", tiles["tile-custom-doc"])
	}
	if tiles[otherTileID] != `{"host":"`+otherOutpost.ID+`","path":"/srv/other/plan.md"}` {
		t.Fatalf("other outpost markdown tile changed = %q", tiles[otherTileID])
	}

	if err := s.DeleteOutpost(newID); err != nil {
		t.Fatalf("DeleteOutpost(%s): %v", newID, err)
	}
	for _, table := range []string{"outpost_outbox", "file_activity", "recent_locations", "markdown_annotation_drafts", "repository_choices"} {
		var left int
		if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM `+table+` WHERE host IN (?, ?)`, oldOutpost.ID, newID).Scan(&left); err != nil {
			t.Fatal(err)
		}
		if left != 0 {
			t.Errorf("%s still has %d rows after DeleteOutpost(%s)", table, left, newID)
		}
	}
}

func rekeyTestTableColumns(t *testing.T, db *sql.DB, table string) map[string]bool {
	t.Helper()
	rows, err := db.Query(`PRAGMA table_info("` + table + `")`)
	if err != nil {
		t.Fatalf("pragma table_info(%s): %v", table, err)
	}
	defer rows.Close()
	cols := map[string]bool{}
	for rows.Next() {
		var cid int
		var name, colType string
		var notNull, pk int
		var dflt any
		if err := rows.Scan(&cid, &name, &colType, &notNull, &dflt, &pk); err != nil {
			t.Fatalf("scan table_info(%s): %v", table, err)
		}
		cols[name] = true
	}
	return cols
}
