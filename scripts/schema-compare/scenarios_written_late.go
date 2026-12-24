package main

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/store"
)

const stored = "2020-01-02T03:04:05Z"

// lit is a SQL text literal. bytesText is one that holds the bytes as they are, UTF-8 or not.
func lit(text string) string { return "'" + strings.ReplaceAll(text, "'", "''") + "'" }

func bytesText(text string) string { return fmt.Sprintf("CAST(X'%x' AS TEXT)", text) }

// before makes home.db at the version ahead of a migration and runs statements on it, with the rows of other homes allowed.
func before(version int, run ...string) func(string) error {
	return func(dir string) error {
		db, err := store.OpenDBAtSchemaVersion(home(dir), version-1)
		if err != nil {
			return err
		}
		defer db.Close()
		ctx := context.Background()
		conn, err := db.Conn(ctx)
		if err != nil {
			return err
		}
		defer conn.Close()
		guards, err := copyGuards(ctx, conn)
		if err != nil {
			return err
		}
		statements := []string{"PRAGMA foreign_keys = OFF"}
		for name := range guards {
			statements = append(statements, "DROP TRIGGER "+name)
		}
		for _, statement := range append(statements, run...) {
			if _, err := conn.ExecContext(ctx, statement); err != nil {
				return fmt.Errorf("%s: %w", statement, err)
			}
		}
		for _, created := range guards {
			if _, err := conn.ExecContext(ctx, created); err != nil && !strings.Contains(err.Error(), "no such table") {
				return fmt.Errorf("%s: %w", created, err)
			}
		}
		return nil
	}
}

func copyGuards(ctx context.Context, conn *sql.Conn) (map[string]string, error) {
	rows, err := conn.QueryContext(ctx, "SELECT name, sql FROM sqlite_master WHERE type = 'trigger' AND name GLOB 'refuse_copied*'")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	guards := map[string]string{}
	for rows.Next() {
		var name, created string
		if err := rows.Scan(&name, &created); err != nil {
			return nil, err
		}
		guards[name] = created
	}
	return guards, rows.Err()
}

func wlLate(version int, name string, run ...string) scenario {
	return scenario{name: fmt.Sprintf("late %d %s", version, name), setup: before(version, run...), mode: fmt.Sprintf("to:%d", version)}
}

func wlCollection(id int, name, fields string) []string {
	return []string{
		fmt.Sprintf("INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (%d, 'core/garden', %s, %s, '%s')", id, lit(name), lit(fields), stored),
		fmt.Sprintf("CREATE TABLE doc_%d (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID", id),
	}
}

func doc(table int, id, bodySQL string) string {
	return fmt.Sprintf("INSERT INTO doc_%d (id, body, rev, created_at, updated_at) VALUES (%s, %s, 3, '%s', '%s')", table, lit(id), bodySQL, stored, stored)
}

func join(parts ...[]string) []string { return slices.Concat(parts...) }

func markdownTile(key string) string {
	sum := sha256.Sum256([]byte(key))
	return "tile-markdown-" + hex.EncodeToString(sum[:8])
}

var markdownPaths = []string{"/notes/a.md", "/notes/b <&>.md", "/notes/c.md", "rel/\xc3\xa9\xe2\x80\xa8.md", "/notes/\xef\xbf\xbd.md", "/notes/dup.md"}

// namedTiles spells the ids that a run made from its own machine id by what they were made from.
func namedTiles(dir string, lines []string) []string {
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(dir, store.HomeDBFileName)+"?mode=ro")
	if err != nil {
		return lines
	}
	defer db.Close()
	var self string
	if db.QueryRow("SELECT id FROM machines WHERE transport = 'self'").Scan(&self) != nil {
		return lines
	}
	pairs := []string{}
	for _, path := range markdownPaths {
		pairs = append(pairs, markdownTile(self+"\x00"+path), "tile-markdown-of-this-machine:"+path)
	}
	replacer := strings.NewReplacer(pairs...)
	for i, line := range lines {
		lines[i] = replacer.Replace(line)
	}
	return lines
}

func shortHost() string {
	host, _ := os.Hostname()
	short, _, _ := strings.Cut(host, ".")
	return short
}

func writtenLateScenarios() []scenario {
	return slices.Concat(
		modelNameScenarios(), gardenBackfillScenarios(), machineScenarios(), folderScenarios(), waitScenarios(),
		queueScenarios(), renameScenarios(), activityScenarios(), alignScenarios(), locationScenarios(), splitScenarios(),
		viewTileScenarios(), droppedViewScenarios(), draftScenarios(),
	)
}

const modelNames = 1795434433082663

func wlRevision(number int, configSQL string) string {
	return fmt.Sprintf("INSERT INTO delegation_preference_revisions (revision, config, created_at) VALUES (%d, %s, '%s')", number, configSQL, stored)
}

func operation(id, request, preferencesSQL string) string {
	return fmt.Sprintf("INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, resolved_preferences, created_at, updated_at) VALUES (%s, lower(hex(randomblob(8))), %s, 'completed', '', 's', %s, '%s', '%s')", id, lit(request), preferencesSQL, stored, stored)
}

func setting(keySQL, valueSQL, copiedFrom string) string {
	return fmt.Sprintf("INSERT OR REPLACE INTO settings (key, value, copied_from) VALUES (%s, %s, %s)", keySQL, valueSQL, lit(copiedFrom))
}

func modelNameScenarios() []scenario {
	rich := `{"roles":[{"name":"a","choices":[{"selection":{"harness":"h","provider":"openai","model":"gpt"}},{"selection":{"provider":"p","model":"p/m"}},{"selection":{"provider":"","model":"m"}},{"selection":{"provider":5,"model":"m"}},{"selection":{"provider":"x","extra":true}},{"selection":"text"},{"selection":{"Provider":"case","model":"kept"}},null,7]},{"choices":"no"},"text"],"fallback":{"selection":{"provider":"a<b>&","model":"é \u2028 \u0001 \t \b \f \n \r \u007f \uffff \/ \" \\"}},"numbers":[1e21,1e20,-0,100.0,12345678901234567890,1.5e-7,0.000001,1E+2,-1e-400,1e-400,0.1,-12.5e3],"dup":1,"dup":{"b":1,"a":2},"é":1,"z":1,"A":1}`
	found := []scenario{
		wlLate(modelNames, "rows that are rewritten",
			wlRevision(1, lit(rich)),
			wlRevision(2, "'null'"), wlRevision(3, "'[]'"), wlRevision(4, "'5'"), wlRevision(5, `'"s"'`), wlRevision(6, "' {} '"),
			wlRevision(7, `'{"fallback":null,"roles":[{"choices":[{"selection":{"provider":"p","model":"m"}}]}],"roles":[]}'`),
			wlRevision(8, bytesText("{\"fallback\":{\"selection\":{\"provider\":\"\xff\xfe\",\"model\":\"m\xc3\"}}}")),
			wlRevision(9, lit(`{"fallback":{"selection":{"provider":"\ud800","model":"\ud83d\ude00\udc00"}}}`)),
			wlRevision(10, `CAST('{"fallback":{"selection":{"provider":"b","model":"lob"}}}' AS BLOB)`),
			wlRevision(11, lit(strings.Repeat("[", 9000)+strings.Repeat("]", 9000))),
			operation("'r1'", "{}", `'{"selection":{"provider":"p","model":"m"},"other":[1.50]}'`),
			operation("'r2'", "{}", "''"),
			operation("'r3'", "{}", `'{"selection":[]}'`),
			operation("'r4'", "{}", "'7'"),
			setting("'model_tier_overrides'", `'[{"harness":"h","provider":"p","model":"m","tier":1},{"harness":"h","model":"p/m","tier":2},{"harness":"g","model":"p/m"},"x",3,{},null,[1],{"harness":1,"model":2}]'`, ""),
			setting("'model_tier_overrides'", `'{"not":"a list"}'`, "home-1"),
			setting("'model_tier_overrides'", "'   '", "home-2"),
			setting("'model_tier_overrides'", "NULL", "home-3"),
			setting("'model_tier_overrides'", "'null'", "home-4"),
		),
	}
	for i, bad := range []string{
		"{", "", "[", `{"a":1}x`, `{"a":1e400}`, `{"a":{"b/c~":[1,-1e999]}}`, "1e400", strings.Repeat("[", 10001),
		`{"a":01}`, `{"a":1.}`, `{"a":-}`, `{"a":1e+}`, `{a:1}`, `{"a" 1}`, `{"a":1 "b":2}`, "[1 2]", "[1,]", `{"a":1,}`,
		`{"a":]`, "[}", "}", "]", `{"a":"\x"}`, "{\"a\":\"\t\"}", `{"a":"\u12"}`, `{"a":"\u12g4"}`, `"\u`, `"\`, `"\u12`,
		"nul", "nulx", "falsx", "tru", "x", "é", "'", "\"", "\x01", "\xff", "\ufeff{}", "\v{}", "  ", `"abc`, "-", "+1", `{"a":1}{`,
		"[\"\\x\xff\"]", "\"\\`\"", "\"\\ \"",
	} {
		found = append(found, wlLate(modelNames, fmt.Sprintf("bad config %d", i), wlRevision(1, bytesText(bad))))
	}
	return append(found,
		wlLate(modelNames, "bad preferences", wlRevision(1, "'{}'"), operation("'r1'", "{}", `'{"selection"'`)),
		wlLate(modelNames, "operation without an id", operation("NULL", "{}", "'{}'")),
		wlLate(modelNames, "bad tier overrides", setting("'model_tier_overrides'", "'[1,'", "")),
		wlLate(modelNames, "nothing to rewrite"),
	)
}

const (
	dispatchMachine = 1795466678307445
	seedAutomation  = 1795485089532374
)

func wlSession(id, hostSQL, copiedFrom, profile, directory string) string {
	columns, values := "", ""
	if copiedFrom != "" {
		columns, values = ", copied_from", ", "+lit(copiedFrom)
	}
	return fmt.Sprintf("INSERT INTO sessions (id, user_label, directory, host, profile_id%s) VALUES (%s, 'label', %s, %s, %s%s)", columns, lit(id), lit(directory), hostSQL, lit(profile), values)
}

func automationRun(id string, definition int, seed, created string) string {
	return fmt.Sprintf("INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, seed_id) VALUES (%s, %d, %s, 1, '{}', 'done', 't', 's', %s, %s, %s)", lit(id), definition, lit("o-"+id), lit(created), lit(created), lit(seed))
}

func binding(id string, definition int, seed, created string) string {
	return fmt.Sprintf("INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, status, created_at, updated_at, seed_id) VALUES (%s, %d, %s, 't', 's', 'released', %s, %s, %s)", lit(id), definition, lit("k-"+id), lit(created), lit(created), lit(seed))
}

func gardenBackfillScenarios() []scenario {
	fields := `[{"name":"a","type":"string","unknown":1e999},null,{}]`
	found := []scenario{
		wlLate(dispatchMachine, "dispatches", join(wlCollection(7, "dispatches", fields), []string{
			wlSession("s1", "'box'", "", "", "/d"),
			wlSession("s2", "'box'", "home-1", "", "/d"),
			wlSession("s3", "''", "", "", "/d"),
			wlSession("s4", "'box'", "", "", "/d"),
			wlSession("s6", "'box'", "", "", "/d"),
			doc(7, "s1", "'{}'"), doc(7, "s2", `'{"x":1}'`), doc(7, "s3", `'{"machine":null}'`),
			doc(7, "s4", `'{"machine":"kept"}'`), doc(7, "s5", "'{}'"), doc(7, "s6", "'[1]'"),
		})...),
		wlLate(dispatchMachine, "no dispatches collection", wlSession("s1", "'box'", "", "", "/d")),
		wlLate(dispatchMachine, "malformed dispatch", join(wlCollection(7, "dispatches", "[]"), []string{wlSession("s1", "'box'", "", "", "/d"), doc(7, "s1", "'{'")})...),
		wlLate(dispatchMachine, "dispatches without their table", wlCollection(7, "dispatches", "null")[0]),
		wlLate(seedAutomation, "seeds", join(wlCollection(3, "seeds", fields), []string{
			doc(3, "both", "'{}'"), doc(3, "zero", `'{"automation_id":0}'`), doc(3, "set", `'{"automation_id":9}'`),
			doc(3, "bound", `'{"automation_id":null}'`), doc(3, "none", "'{}'"), doc(3, "", "'{}'"), doc(3, "text", `'{"automation_id":"0"}'`),
			automationRun("r1", 1, "both", "2020-01-01"), automationRun("r2", 2, "both", "2020-01-02"), automationRun("r3", 3, "both", "2020-01-02"),
			automationRun("r4", 4, "zero", "2020-01-01"), automationRun("r5", 5, "set", "2020-01-01"), automationRun("r6", 6, "", "2020-01-01"),
			automationRun("r7", 8, "text", "2020-01-01"),
			binding("b1", 7, "bound", "2020-01-01"), binding("b2", 8, "both", "2021-01-01"),
		})...),
		wlLate(seedAutomation, "no seeds collection"),
	}
	for i, bad := range []string{
		"{", "", "{}", "1", `"x"`, "true", "[1]", `["x"]`, "[[]]", "[{},true]", `[{"name":5}]`, `[{"TYPE":[]}]`,
		`[{},{"Name":{}}]`, `[{"type":false,"name":1}]`,
	} {
		found = append(found, wlLate(dispatchMachine, fmt.Sprintf("bad fields %d", i), wlCollection(7, "dispatches", bad)...))
	}
	return append(found,
		wlLate(seedAutomation, "bad seed fields", wlCollection(3, "seeds", "{")...),
		wlLate(dispatchMachine, "fields named in any case", wlCollection(7, "dispatches", `[{"NAME":"a","Type":"b","ſ":1}]`)...),
	)
}

const machineIDs = 1795743017234424

func desktop(id, profile, orderKey, treeSQL, activeSQL, focusSQL string) string {
	return fmt.Sprintf("INSERT INTO desktops (id, profile_id, order_key, tree_json, active_pane_id, focus_history, created_at, updated_at) VALUES (%s, %s, %s, %s, %s, %s, '%s', '%s')", id, lit(profile), lit(orderKey), treeSQL, activeSQL, focusSQL, stored, stored)
}

func machineScenarios() []scenario {
	hashed := markdownTile("/notes/a.md")
	hashedB := markdownTile("/notes/b <&>.md")
	rich := []string{
		"INSERT INTO outposts (id, name, destination, host_key, daemon_id, added_at, paired_at, home) VALUES ('op1', 'Box', 'me@box', 'key', 'daemon', '2020-01-01', '2020-01-02', '/home/me')",
		"INSERT INTO outposts (id, name, destination, added_at) VALUES ('op2', 'Other', 'me@other', '2020-01-01')",
		wlSession("own", "''", "", "", "/d"), wlSession("far", "'op1'", "", "", "/d"), wlSession("copied", "'elsewhere'", "home-1", "", "/d"),
		"INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t1', 'far')",
		"INSERT INTO recent_locations (host, path, last_seen) VALUES ('', '/a', '2020-01-01'), ('op1', '/b', '2020-01-01')",
		"INSERT INTO file_activity (path, source, last_at, host) VALUES ('/a', 'open', '2020-01-01', ''), ('/b', 'open', '2020-01-01', 'op1')",
		"INSERT INTO markdown_annotation_drafts (path, annotations_json, generation, updated_at, host) VALUES ('/a', '[]', 1, '2020-01-01', '')",
		"INSERT INTO code_nav_setups (host, repository, language, session_id) VALUES ('', 'r', 'go', 'own')",
		operation("'r1'", `{"resolved_host":""}`, "''"), operation("'r2'", `{"resolved_host":"op1"}`, "''"),
		operation("'r3'", "{}", "''"), operation("'r4'", "not json", "''"),
		setting("'new_session_yolo_local'", "'1'", ""),
		setting("'new_session_yolo_local'", "'copied'", "home-1"),
		setting("'new_session_yolo_localx'", "'near'", ""),
		setting("'code_review_setup_offer_local_/repo'", "'x'", ""),
		setting("'code_review_setup_offer_local_new_session_destination_local_'", "'nested'", ""),
		setting("'code_review_setup_offer_local_copied'", "'x'", "home-1"),
		setting("'new_session_destination_local_é repo'", "NULL", ""),
		setting("'new_session_destination_local_'", "X'00ff'", ""),
		setting("'new_session_destination_local_int'", "5", ""),
		setting("'new_session_destination_local_float'", "1.5e30", ""),
		setting(bytesText("new_session_destination_local_\xff"), bytesText("\xfe"), ""),
		setting("'theme'", "'dark'", ""),
	}
	garden := join(
		wlCollection(7, "dispatches", "[]"), wlCollection(8, "beds", "[]"),
		[]string{
			doc(7, "d1", `'{"machine":""}'`), doc(7, "d2", `'{"machine":"op1"}'`), doc(7, "d3", "'{}'"),
			doc(8, "b1", `'{"repo_paths":[{"machine":"","path":"a"},{"machine":"op1","path":"b"},{"path":"c"}]}'`),
			doc(8, "b2", `'{"repo_paths":[]}'`), doc(8, "b3", "'{}'"), doc(8, "b4", `'{"repo_paths":[{"machine":"","n":1.50}]}'`),
		},
	)
	tile := func(id, params string) string {
		return `{"type":"tile","tile_kind":"markdown","tile_id":"` + id + `","tile_params":"` + params + `"}`
	}
	trees := []string{
		desktop("'d1'", "p", "a", lit(`{"type":"split","split_id":"s","direction":"vertical","ratio":0.5,"children":[`+tile(hashed, "/notes/a.md")+","+tile("tile-x", "  /notes/b <&>.md  ")+","+tile("tile-y", `{\"host\":\"h\"}`)+`,{"type":"pane","pane_id":"p1"},{"type":"tile","tile_kind":"browser","tile_id":"b","tile_params":"http://x"}]}`), lit(hashed), lit(`["`+hashed+`","p1","tile-x","`+hashed+`"]`)),
		desktop("'d2'", "p", "b", lit(tile(hashed, "/notes/a.md")), lit(hashed), "'not json'"),
		desktop("'d3'", "p", "c", lit(tile(hashedB, "/notes/b <&>.md")), "''", "'null'"),
		desktop("'d4'", "p", "d", lit(tile(hashed, "/notes/a.md")), "'other'", lit(`[null,"`+hashed+`"]`)),
		desktop("'d5'", "p", "e", lit(`{"type":"tile","tile_kind":"markdown","tile_id":"other","tile_params":"rel/é\u2028.md","n":[1.50E+2,12345678901234567890123,-0,1e999],"html":"<&>","dup":1,"dup":2,"children":"none","Z":1,"a":{}} trailing `), "''", "'[1]'"),
		desktop("'d6'", "p", "f", lit(`"markdown"`), "''", "'[]'"),
		desktop("'d7'", "p", "g", lit(`{"type":"split","children":[`+tile("e", "")+","+tile("s", "   ")+`,{"type":"tile","tile_kind":"markdown","tile_params":5},{"type":"Tile","tile_kind":"markdown","tile_params":"x"},{"Type":"tile","tile_kind":"markdown","tile_params":"x"},{"type":"split","children":[`+tile("deep", "/notes/c.md")+`]}]}`), "'deep'", `'["deep"]'`),
		desktop("'d8'", "p", "h", bytesText("{\"type\":\"tile\",\"tile_kind\":\"markdown\",\"tile_params\":\"/notes/\xff.md\",\"tile_id\":\"q\"}"), bytesText("\xff"), bytesText("[\"\xfe\"]")),
		desktop("'d9'", "p", "i", lit(`[`+tile(hashed, "/notes/a.md")+"]"), "''", "'[]'"),
		desktop("'d10'", "p", "j", lit(`{"children":[`+tile(hashed, "/notes/a.md")+`],"children":[`+tile(markdownTile("/notes/dup.md"), "/notes/dup.md")+`]}`), lit(markdownTile("/notes/dup.md")), "'[]'"),
	}
	found := []scenario{
		wlLate(machineIDs, "rows that name this machine", join(rich, garden, trees)...),
		wlLate(machineIDs, "nothing of this machine"),
		wlLate(machineIDs, "a deep tree", desktop("'d'", "p", "a", lit(nested(4000, tile(hashed, "/notes/a.md"))), lit(hashed), "'[]'")),
		wlLate(machineIDs, "no garden collections but desktops", trees...),
		wlLate(machineIDs, "machines already there", "CREATE TABLE machines (x)"),
		wlLate(machineIDs, "a table is gone", "DROP TABLE code_nav_setups"),
		wlLate(machineIDs, "no delegation operations", "DROP TABLE delegation_operations"),
		wlLate(machineIDs, "bad dispatch fields", wlCollection(7, "dispatches", "{")...),
		wlLate(machineIDs, "bad bed fields", join(wlCollection(7, "dispatches", "[]"), wlCollection(8, "beds", "1"))...),
		wlLate(machineIDs, "malformed bed", join(wlCollection(8, "beds", "[]"), []string{doc(8, "b", "'{'")})...),
		wlLate(machineIDs, "desktop without an id", desktop("NULL", "p", "a", lit(`{"x":"markdown"}`), "''", "'[]'")),
	}
	for i, bad := range []string{
		`markdown "markdown"`, `{"x":"markdown"`, `["markdown",]`, `]"markdown"`, `}"markdown"`, `{"markdown" 1}`, `{"x":"markdown",}`, `  tru"markdown"`,
		`{"markdown":01}`, `"markdown` + "\x00" + `"`,
	} {
		found = append(found, wlLate(machineIDs, fmt.Sprintf("bad tree %d", i), desktop("'d'", "p", "a", bytesText(bad), "''", "'[]'")))
	}
	return found
}

const (
	selfName    = 1795791471971587
	copyNames   = 1795810551524491
	homeDesktop = 1795819946755585
)

func folder(idSQL, rootSQL string) string {
	return fmt.Sprintf("INSERT INTO notebook_folders (id, folder_key, root_path, created_at) VALUES (%s, 'k', %s, '%s')", idSQL, rootSQL, stored)
}

func machine(id, name, transport string) string {
	return fmt.Sprintf("INSERT INTO machines (id, name, transport, destination, added_at) VALUES (%s, %s, %s, %s, '%s')", lit(id), lit(name), lit(transport), lit("to-"+id), stored)
}

func profile(idSQL, deleted string) string {
	return fmt.Sprintf("INSERT INTO profiles (id, name, created_at, deleted_at) VALUES (%s, lower(hex(randomblob(8))), '%s', %s)", idSQL, stored, lit(deleted))
}

func folderScenarios() []scenario {
	found := []scenario{
		wlLate(selfName, "named after the host", machine("m1", "elsewhere", "ssh")),
		wlLate(selfName, "another machine has the name", machine("m1", strings.ToUpper(shortHost()), "reverse")),
		wlLate(selfName, "already named", "UPDATE machines SET name = 'mine'"),
		wlLate(selfName, "no row for this machine", "DELETE FROM machines"),
		wlLate(selfName, "no machines", "DROP TABLE machines"),
	}
	roots := []string{"/a/My Notes", "/x/ÄÖ İ K ẞ", "/", "", "rel", "/a/b///", ".", "..", "/a/.hidden", "/A_B-C.9", "/tab\there", "é"}
	folders := []string{folder("'bytes'", bytesText("/x/A\xff\xfeB")), folder("7", bytesText("/blob")), folder("'cut'", bytesText("/x/a\xe2\x80z"))}
	for i, root := range roots {
		folders = append(folders, folder(lit(fmt.Sprint("f", i)), lit(root)))
	}
	found = append(found,
		wlLate(copyNames, "copy names", folders...),
		wlLate(copyNames, "no folders"),
		wlLate(copyNames, "folder without an id", folder("NULL", "'/a'")),
		wlLate(copyNames, "column already there", "ALTER TABLE notebook_folders ADD COLUMN copy_name TEXT"),
		wlLate(homeDesktop, "profiles get a home",
			profile("'p1'", ""), profile("'p2'", ""), profile("'gone'", "2020-01-01"), profile(bytesText("p\xff"), ""),
			desktop("'d1'", "p1", "a", "''", "''", "'[]'"), desktop("'d2'", "p1", "i", "''", "''", "'[]'"),
			desktop("'d3'", "p2", "01", "''", "''", "'[]'"),
		),
		wlLate(homeDesktop, "nothing sorts first", desktop("'d1'", "p1", "0", "''", "''", "'[]'"), profile("'p1'", "")),
		wlLate(homeDesktop, "nothing sorts before two zeros", desktop("'d1'", "p1", "00", "''", "''", "'[]'"), profile("'p1'", "")),
		wlLate(homeDesktop, "profile without an id", profile("NULL", "")),
		wlLate(homeDesktop, "home id taken", profile("'p1'", ""), desktop("'p1/home'", "other", "a", "''", "''", "'[]'")),
		wlLate(homeDesktop, "kind already there", "ALTER TABLE desktops ADD COLUMN kind TEXT"),
	)
	return found
}

const seedWaits = 1795955813372625

func standby(seed, tender string) string {
	return fmt.Sprintf("INSERT INTO seed_standby (seed_id, profile_id, tender, note, set_at, set_by) VALUES (%s, 'p', %s, 'note é', '2020-01-01T00:00:00Z', 'me')", lit(seed), lit(tender))
}

func reminder(seedSQL, atSQL, storedSQL string) string {
	return fmt.Sprintf("INSERT INTO seed_reminders (seed_id, remind_at, reminder) VALUES (%s, %s, %s)", seedSQL, atSQL, storedSQL)
}

func alone(seed, tender, written string) []string {
	return []string{doc(3, seed, lit(`{"profile_id":"p1","tender":"`+tender+`"}`)), reminder(lit(seed), "1600000000", bytesText(written))}
}

func waitScenarios() []scenario {
	rows := join(wlCollection(3, "seeds", "broken fields are not read"), []string{
		standby("both", "t1"), standby("lonely", "t2"), standby("untended", ""),
		reminder("'both'", "1500000000", "'not read'"),
		"INSERT INTO profile_settings (profile_id, key, value) SELECT id, 'garden.tender_resume', ' AnY ' FROM profiles",
		profile("'p1'", ""), profile("'p2'", ""),
		"INSERT INTO profile_settings (profile_id, key, value) VALUES ('p1', 'garden.tender_resume', 'watches'), ('p2', 'garden.tender_resume', 'off'), ('p1', 'other', 'any')",
		doc(3, "numbers", `'{"profile_id":5,"tender":1.5}'`), reminder("'numbers'", "7.0", "'{}'"),
		doc(3, "nothing", "'{}'"), reminder("'nothing'", "1600000000", "'{}'"),
		reminder("'no seed'", "1600000000", "'not read'"),
		doc(3, "textual", `'{"tender":"t"}'`), reminder("'textual'", "' 12'", "'null'"),
	})
	for i, written := range []string{
		`{"message":"m <&> \u2028","set_at":"2026-01-02T03:04:05.123456789+02:00","set_by":"x"}`,
		`{"MESSAGE":"upper","Set_At":"2026-01-02T3:04:05,5Z","ſET_BY":"y","extra":1e999,"setat":"no"}`,
		`{}`, `null`, `{"message":null,"set_at":null,"set_by":null}`,
		`{"message":"a","message":"b","set_at":"2020-01-01T00:00:00Z","set_at":"2021-01-01T00:00:00Z","set_at":null}`,
		`{"set_at":"0000-01-01T00:00:00Z"}`, `{"set_at":"9999-12-31T23:59:59.999999999-23:59"}`,
		`{"set_at":"2024-02-29T00:00:00.1234567891234Z"}`, `{"set_at":"2026-03-01T00:00:00+24:00"}`,
		`{"set_at":"2026-03-01T00:00:00-23:60","message":"\ud800"}`, `{"set_at":"2000-02-29T23:59:59.000Z"}`,
		`{"set_at":"1969-12-31T23:59:59.5Z"}`, `{"set_at":"0001-01-01T00:00:00Z"}`,
	} {
		rows = append(rows, alone(fmt.Sprint("good", i), "t", written)...)
	}
	found := []scenario{
		wlLate(seedWaits, "waits", append(rows, alone("untended alone", "", "{}")...)...),
		wlLate(seedWaits, "no seeds collection", standby("lonely", "t"), reminder("'alone'", "1", "'not read'")),
		wlLate(seedWaits, "nothing to move"),
		wlLate(seedWaits, "malformed seed ends the reading", join(wlCollection(3, "seeds", "[]"), alone("a", "t", "{}"), []string{doc(3, "b", "'{'"), reminder("'b'", "1", "'{}'")}, alone("c", "t", "{}"))...),
		wlLate(seedWaits, "deadline that is no number", join(wlCollection(3, "seeds", "[]"), []string{doc(3, "a", "'{}'"), reminder("'a'", "'soon'", "'{}'")})...),
		wlLate(seedWaits, "deadline that is a fraction", join(wlCollection(3, "seeds", "[]"), []string{doc(3, "a", "'{}'"), reminder("'a'", "1.5", "'{}'")})...),
		wlLate(seedWaits, "reminder without a seed id", join(wlCollection(3, "seeds", "[]"), []string{doc(3, "", "'{}'"), "INSERT INTO seed_reminders (seed_id, remind_at, reminder) VALUES (NULL, 1, '{}')"})...),
		wlLate(seedWaits, "waits already there", "CREATE TABLE seed_waits (x)"),
		wlLate(seedWaits, "no standby", "DROP TABLE seed_standby"),
		wlLate(seedWaits, "no profile settings", "DROP TABLE profile_settings"),
	}
	times := []string{
		"", "x", "2026", "202", "+2026-01-01T00:00:00Z", "2026-13-01T00:00:00Z", "2026-00-01T00:00:00Z", "2026-02-29T00:00:00Z", "1900-02-29T00:00:00Z",
		"2026-04-31T00:00:00Z", "2026-01-00T00:00:00Z", "2026-01-32T00:00:00Z", "2026-01-01T24:00:00Z", "2026-01-01T00:60:00Z", "2026-01-01T00:00:60Z",
		"2026-01-01T00:00:00+25:00", "2026-01-01T00:00:00+00:61", "2026-01-01T00:00:00+2a:00", "2026-01-01T00:00:00*01:00", "2026-01-01T00:00:00+0000",
		"2026-01-01T00:00:00", "2026-01-01T00:00:00z", "2026-01-01T00:00:00Zx", "2026-01-01T00:00:00+01:00x", "2026-01-01", "2026-1-01T00:00:00Z",
		"2026-01-1T00:00:00Z", "2026-01-01t00:00:00Z", "2026-01-01 00:00:00Z", "2026-01-01T0:0:00Z", "2026-01-01T000:00:00Z", "2026-01-01T00:00:0Z",
		"2026-01-01T00:00:00.Z", "2026-01-01T00:00:00,x", "2026-é", `2026-01-01T00:00:00\u005a`, `\"2026\"`, `a\/b\n\ud800`, `\u00322026-01-01T00:00:00Z`, "2026/01/01", "2026-01-01T-1:00:00Z",
		"2026-02-30T25:00:00Z", "2026-02-30T00:00:00Zx",
	}
	var bad []string
	for _, at := range times {
		bad = append(bad, `{"set_at":"`+at+`"}`)
	}
	bad = append(bad,
		"", "{", "[]", "5", `"s"`, "true", `{"message":5}`, `{"set_by":[]}`, `{"Message":{}}`, `{"set_at":5}`, `{"SET_AT":{}}`,
		`{"set_at":[]}`, `{"set_at":true}`, `{"message":5,"set_at":"bad"}`, `{"set_at":"bad","message":5}`, `{"message":5,"set_at":5}`,
		`{"set_at":5,"set_by":1}`, `{"message":5,"set_at":"2026"} x`, "{\"set_at\":\"\xff\"}", "\xff",
		"{\"message\":\"\\\xff\"}", "{\"message\":\"\\u00\xff0\"}",
	)
	for i, written := range bad {
		found = append(found, wlLate(seedWaits, fmt.Sprintf("bad reminder %d", i), join(wlCollection(3, "seeds", "[]"), alone("a", "t", written))...))
	}
	return found
}

const joinQueue = 1796389275955653

func definition(id int, specSQL string) string {
	return fmt.Sprintf("INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at) VALUES (%d, 'n%d', 1, 1, %s, '%s', '%s')", id, id, specSQL, stored, stored)
}

func queueScenarios() []scenario {
	good := []string{
		`{"name":"n","prompt":"p"}`, `{"a":1}`, "{}", `{"name":1,"name":2}`,
		`{"a":{"name":"x"},"b":[1,"<&>"],"\u006eame":"y","z":true,"n":null,"f":false}`,
		` { "a" : 1 , "b" : "<x>" , "c" : [ 1 , { } ] } `, `{"<k>é\u2028\ud800":1.50E+2,"\n":"\/"}`,
		`{"a":1}//c`, `{"member":""}`, `{"member":"someone"}`, `{"join_queue":false}`, `{"name":[]}`,
		"\t\r\n {\t\"a\"\r:\n-0 ,\r \"name\" : 12345678901234567890 }\n",
		"{\"k\xff\":\"v\xfe\",\"name\":\"\xc3\"}",
	}
	var rows []string
	for i, spec := range good {
		rows = append(rows, definition(i+1, bytesText(spec)))
	}
	found := []scenario{
		wlLate(joinQueue, "specs that join", rows...),
		wlLate(joinQueue, "no specs"),
		wlLate(joinQueue, "a spec SQLite cannot read ends the reading", definition(1, "'{}'"), definition(2, "'not json'"), definition(3, "'{}'")),
		wlLate(joinQueue, "a spec SQLite cannot read stands first", definition(1, "'{'"), definition(2, "'{}'")),
		wlLate(joinQueue, "spec that is null", "ALTER TABLE automation_definitions RENAME TO old", "CREATE TABLE automation_definitions (id INTEGER PRIMARY KEY, spec_json TEXT)", "INSERT INTO automation_definitions VALUES (1, NULL)"),
		wlLate(joinQueue, "id that is text", "ALTER TABLE automation_definitions RENAME TO old", "CREATE TABLE automation_definitions (id TEXT, spec_json TEXT)", "INSERT INTO automation_definitions VALUES ('a', '{}')"),
	}
	for i, spec := range []string{
		"{a:1}", "{'a':1}", `{"a":1,}`, `{"a":.5}`, `{"a":+1}`, `{"a":Infinity}`, `{"a":-Infinity}`, `{"a":NaN}`, `{"a":0x1F}`,
		`{"a":1.}`, `{"a":1.}x`, `{/*c*/"a":1}`, `{"a":/*c*/1}`, `{"a":1,/*c*/"b":2}`, `{"a"/*c*/:1}`, `{"a":1/*c*/}`,
		`/*c*/{"a":1}`, "// c\n{}", `{"a":{b:1}}`, `{"a":[1,]}`, `{"a":{"b":1,}}`, `{"a":{"b":]}}`, `{"a":[{"b":]}]}`,
		`{"a":[}]}`, "[1]", "5", `"é\u0001"`, "null", "[\"\xff\t\"]", `{"a":"\x41"}`, `{"a":'s'}`, `{"a":"\'"}`, `{"a":"\0"}`, `{"a":"\v"}`,
		"{\"a\":\"\t\"}", "{\"a\":\"x\\\ny\"}", "{\v\"a\":1}", "{\f\"a\":1}", "{\"a\":1\xc2\xa0}", "\xef\xbb\xbf{}", `{a:1,"b":2}`, `{"b":2,a:1}`,
		`{"a":1,a:2}`, `{"a":1 /* */ ,}`, `{"a":[1,2,],"b":1}`, `{"a":{"b":/*c*/1}}`, `{"a":05}`, `{"a":-.5}`,
		`{"a":"\u12"}`, `{$a:1}`, `{"a":1,,}`,
	} {
		found = append(found, wlLate(joinQueue, fmt.Sprintf("odd spec %d", i), definition(7, bytesText(spec))))
	}
	return found
}

const fileRename = 1796682782768354

func renameScenarios() []scenario {
	collections := join(wlCollection(1, "notes", "[]"), wlCollection(2, "seeds", "[]"))
	evidence := `{"check_results":{"a":{"report":{"evidence":[{"artifact":"x.md","n":1.50},{"file":"y"},{"artifact":null,"file":"old"},"s",null]}},"b":{"report":{"evidence":"no"}},"c":"no","d":{"report":{"evidence":[{"artifact":{"artifact":1}}]}}},"artifact":"kept","html":"<&>\u2028","big":12345678901234567890}`
	rows := join(collections, []string{
		"INSERT INTO bus_events (name, created_at) VALUES ('garden.seed.artifact.changed', '2020-01-01'), ('other', '2020-01-01')",
		"INSERT INTO garden_seed_event_sources (source_kind, source_id, event_name, event_seq) VALUES ('s', '1', 'garden.seed.artifact.changed', 1)",
		doc(1, "a", `'{"artifact":"a.md","document":"old","z":[1e21,-0]}'`), doc(1, "b", `'{"artifact":null}'`),
		doc(1, "c", `'{"other":"artifact","nested":{"artifact":1}}'`), doc(1, "d", "'null'"), doc(1, "e", `'{"Artifact":"case"}'`),
		doc(1, "f", `'{"artifact":1,"artifact":2}'`), doc(1, "g", bytesText("{\"artifact\":\"\xff\"}")),
		doc(1, "h", `CAST('{"artifact":"blob"}' AS BLOB)`),
		doc(2, "seed", lit(evidence)),
		doc(2, "none", `'{"check_results":[{"report":{"evidence":[{"artifact":1}]}}],"x":"artifact"}'`),
		doc(2, "shadowed", `'{"check_results":{"a":{"report":{"evidence":[{"artifact":1}]}},"a":{}}}'`),
	})
	found := []scenario{
		wlLate(fileRename, "names and documents", rows...),
		wlLate(fileRename, "no collections"),
		wlLate(fileRename, "source already renamed", "INSERT INTO garden_seed_event_sources (source_kind, source_id, event_name, event_seq) VALUES ('s', '1', 'garden.seed.artifact.changed', 1), ('s', '1', 'garden.seed.file.changed', 2)"),
		wlLate(fileRename, "bad note fields", wlCollection(1, "notes", "{")...),
		wlLate(fileRename, "no table of notes", wlCollection(1, "notes", "[]")[0]),
	}
	for i, body := range []string{
		`{"artifact"`, `["artifact"]`, `"artifact"`, `{"artifact":1,"x":1e400}`, `{"artifact":{"a/b":[0,-1e400]}}`, `x "artifact"`, `5 "artifact"`,
	} {
		found = append(found, wlLate(fileRename, fmt.Sprintf("bad note %d", i), join(wlCollection(1, "notes", "[]"), []string{doc(1, "n", lit(body))})...))
	}
	return found
}

const (
	activityProfiles = 1796690550440126
	selfFromCopies   = 1797820455296654
	locationProfiles = 1797823533331608
)

const thisMachine = "(SELECT id FROM machines WHERE transport = 'self')"

// tree is where a scenario of folders makes them: beside the folder of databases, so that both opens see one copy.
func tree(dir string) string { return filepath.Join(filepath.Dir(dir), "tree") }

func notebooks(version int, name string, env map[string]string, run func(tree string) []string) scenario {
	return scenario{
		name: fmt.Sprintf("late %d %s", version, name), mode: fmt.Sprintf("to:%d", version), env: env,
		setup: func(dir string) error {
			at := tree(dir)
			for _, folder := range []string{"vault/inner", "other", "data/notebook", "vault-b"} {
				if err := os.MkdirAll(filepath.Join(at, folder), 0o700); err != nil {
					return err
				}
			}
			for link, to := range map[string]string{"link": "vault", "loop": "loop", "up": "vault/inner/..", "dangling": "nowhere"} {
				if err := os.Symlink(to, filepath.Join(at, link)); err != nil {
					return err
				}
			}
			return before(version, run(at)...)(dir)
		},
	}
}

func rooted(id, root string) []string {
	return []string{
		profile(lit(id), ""),
		fmt.Sprintf("INSERT INTO profile_settings (profile_id, key, value) VALUES (%s, 'notebook.root', %s)", lit(id), lit(root)),
	}
}

func activity(pathSQL, source, sessionSQL, hostSQL string) string {
	return fmt.Sprintf("INSERT INTO file_activity (path, source, session_id, last_at, count, host, use_score) VALUES (%s, %s, %s, '%s', 2, %s, 1.5)", pathSQL, lit(source), sessionSQL, stored, hostSQL)
}

func activities(paths ...string) []string {
	var rows []string
	for _, path := range paths {
		rows = append(rows, activity(lit(path), "open", "NULL", thisMachine))
	}
	return rows
}

func activityScenarios() []scenario {
	userHome, _ := os.UserHomeDir()
	everyRoot := func(at string) []string {
		return join(
			rooted("vault", at+"/vault"), rooted("linked", at+"/link"), rooted("inner", at+"/vault/inner"), rooted("other", "  "+at+"/other/ \n"),
			rooted("tilde", "~/attn-compare-nowhere"), rooted("relative", "relative/dir"), rooted("loop", at+"/loop"),
			rooted("missing", at+"/missing/deeper"), rooted("vaultb", at+"/vault-b/./x/.."), rooted("dangling", at+"/dangling"), rooted("dot", "."),
			[]string{
				wlSession("with-profile", thisMachine, "", "other", "/d"), wlSession("without", thisMachine, "", "", "/d"),
				activity("'/by/session'", "open", "'with-profile'", thisMachine), activity(lit(at+"/vault/n.md"), "edit", "'without'", thisMachine),
				activity(lit(at+"/vault/m.md"), "open", "'gone'", "'another-machine'"),
				activity(bytesText(at+"/vault-b/\xff.md"), "open", "NULL", thisMachine),
			},
			activities(
				at+"/vault/a.md", at+"/link/b.md", at+"/vault/inner/c.md", at+"/up/d.md", at+"/other/e.md", at+"/other", at+"/otherwise/f.md",
				userHome+"/attn-compare-nowhere/g.md", "relative/dir/h.md", "relative/other.md", at+"/loop/i.md", at+"/missing/deeper/j.md",
				at+"/vault-b/k.md", at+"/nowhere/l.md", at+"/dangling/m.md", at+"/data/notebook/n.md", at+"/vault/../o.md", "/outside",
				userHome+"/attn-notebook/p.md", userHome+"/attn-notebook-zz/q.md", "",
			),
		)
	}
	unset := map[string]string{"ATTN_DATA_DIR": "<unset>"}
	found := []scenario{
		notebooks(activityProfiles, "roots of profiles", map[string]string{"ATTN_DATA_DIR": "<tree>/data"}, everyRoot),
		notebooks(activityProfiles, "default root under the home folder", unset, everyRoot),
		notebooks(activityProfiles, "default root of an instance", map[string]string{"ATTN_DATA_DIR": "<unset>", "ATTN_INSTANCE": "zz"}, everyRoot),
		notebooks(activityProfiles, "root that is the home folder", unset, func(at string) []string {
			return join(rooted("homely", "~"), rooted("inside", "~/attn-notebook/sub"), activities(userHome+"/x.md", userHome+"/attn-notebook/sub/y.md", userHome+"/attn-notebook/z.md", at+"/z"))
		}),
		notebooks(activityProfiles, "one profile takes the rest", unset, func(at string) []string {
			return activities(at+"/vault/a.md", "/outside")
		}),
		notebooks(activityProfiles, "no row for this machine", unset, func(at string) []string {
			return join(activities(at+"/vault/a.md"), rooted("vault", at+"/vault"), []string{"DELETE FROM machines"})
		}),
		notebooks(activityProfiles, "a column the new table lacks", unset, func(string) []string {
			return []string{`ALTER TABLE file_activity ADD COLUMN "a""b" TEXT`}
		}),
		notebooks(activityProfiles, "no sessions", unset, func(string) []string { return []string{"DROP TABLE sessions"} }),
		notebooks(activityProfiles, "root that is null", unset, func(at string) []string {
			return []string{profile("NULL", "")}
		}),
	}
	return found
}

func copiedSession(id, host string) string { return wlSession(id, lit(host), "home-1", "", "/d") }

func alignRows() []string {
	rows := []string{copiedSession("c1", "their-id"), copiedSession("c2", "their-id")}
	for _, host := range []string{thisMachine, "'their-id'"} {
		for _, key := range []string{"'clash'", "'own-' || " + host} {
			rows = append(rows,
				fmt.Sprintf("INSERT OR IGNORE INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES (%s, 's', 'a', 's', 'm', 'b', 'c', %s)", key, host),
				fmt.Sprintf("INSERT OR IGNORE INTO ask_references (ask_id, amendment, seq, kind, text, host, path, line) VALUES (%s, 0, 0, 'k', 't', %s, 'p', 1)", key, host),
				fmt.Sprintf("INSERT OR IGNORE INTO recent_locations (host, path, last_seen) VALUES (%s, %s, 'x')", host, key),
				fmt.Sprintf("INSERT OR IGNORE INTO file_activity (path, source, last_at, host) VALUES (%s, 'o', 'x', %s)", key, host),
				fmt.Sprintf("INSERT OR IGNORE INTO markdown_annotation_drafts (path, annotations_json, generation, updated_at, host) VALUES (%s, '[]', 1, 'x', %s)", key, host),
				fmt.Sprintf("INSERT OR IGNORE INTO code_nav_setups (host, repository, language, session_id) VALUES (%s, %s, 'go', 's')", host, key),
				fmt.Sprintf("INSERT OR IGNORE INTO view_drafts (host, path, row, part, answer_json, profile_id) VALUES (%s, %s, 'r', 'p', '{}', 'p')", host, key),
				fmt.Sprintf("INSERT OR IGNORE INTO view_sends (host, path, sent_at, responses, told, profile_id) VALUES (%s, %s, 'x', 'r', 1, 'p')", host, key),
				fmt.Sprintf("INSERT OR IGNORE INTO repository_choices (identity, host) VALUES (%s, %s)", key, host),
				fmt.Sprintf("INSERT OR IGNORE INTO views (profile_id, name, version, machine_id) VALUES ('p', %s || %s, 1, %s)", key, host, host),
				fmt.Sprintf("INSERT OR IGNORE INTO view_started (profile_id, view, machine_id, line, script_sha256, started_at) VALUES ('p', 'v', %s, %s, 'h', 'x')", host, key),
			)
		}
	}
	return rows
}

func alignScenarios() []scenario {
	return []scenario{
		wlLate(selfFromCopies, "takes the id of its copies", alignRows()...),
		wlLate(selfFromCopies, "outpost stays", append(alignRows(), machine("m1", "n", "ssh"))...),
		wlLate(selfFromCopies, "sessions of its own", append(alignRows(), wlSession("own", thisMachine, "", "", "/d"))...),
		wlLate(selfFromCopies, "copies of two hosts", append(alignRows(), copiedSession("c3", "third"))...),
		wlLate(selfFromCopies, "copies of itself", wlSession("c1", thisMachine, "home-1", "", "/d")),
		wlLate(selfFromCopies, "no copies"),
		wlLate(selfFromCopies, "no row for this machine", "DELETE FROM machines"),
		wlLate(selfFromCopies, "no table of views", append(alignRows(), "DROP TABLE views")...),
		wlLate(selfFromCopies, "no table of asks", copiedSession("c1", "their-id"), "DROP TABLE asks"),
		wlLate(selfFromCopies, "host that is not UTF-8", wlSession("c1", bytesText("h\xff"), "home-1", "", "/d")),
	}
}

func location(hostSQL, path, repo string) string {
	return fmt.Sprintf("INSERT INTO recent_locations (host, path, last_seen, use_count, repo_root) VALUES (%s, %s, '%s', 3, %s)", hostSQL, lit(path), stored, repo)
}

func locationScenarios() []scenario {
	rows := []string{
		location(thisMachine, "/work/a", "NULL"), location(thisMachine, "/work/b", "'/repo'"), location("'box'", "/work/a", "''"),
		location(thisMachine, "/nobody", "NULL"), location("'box'", "/repo-only", "'/repo'"),
		wlSession("s1", thisMachine, "", "p1", "/work/a"), wlSession("s2", thisMachine, "", "p2", "/work/a"), wlSession("s3", thisMachine, "", "p1", "/repo"),
		wlSession("s4", "'box'", "", "p3", "/work/a"), wlSession("s5", thisMachine, "", "", "/nobody"),
		"DROP TRIGGER machine_required_sessions_insert",
		wlSession("s6", "''", "", "p4", "/work/b"),
	}
	return []scenario{
		wlLate(locationProfiles, "places of profiles", append(rows, profile("'p1'", ""), profile("'p2'", ""))...),
		wlLate(locationProfiles, "one live profile", append(rows, profile("'gone'", "2020-01-01"))...),
		wlLate(locationProfiles, "no row for this machine", append(rows, "DELETE FROM machines", "DROP TRIGGER machine_required_recent_locations_insert", location("''", "/work/a", "NULL"))...),
		wlLate(locationProfiles, "no machines", "DROP TABLE machines"),
		wlLate(locationProfiles, "a column the new table lacks", "ALTER TABLE recent_locations ADD COLUMN extra TEXT"),
		wlLate(locationProfiles, "nothing seen"),
	}
}

const (
	splitStorage = 1797838018224678
	viewTiles    = 1797979572636696
	droppedViews = 1797985168201440
	drafts       = 1798072600544583
)

func splitScenarios() []scenario {
	rows := []string{
		machine("m1", "far", "ssh"), machine("m2", "back", "reverse"),
		wlSession("own", thisMachine, "", "", "/d"), wlSession("copy", "'m1'", "home-1", "", "/d"),
		"INSERT INTO session_runtime (session_id, state, home_id) VALUES ('own', 'idle', ''), ('copy', 'idle', ''), ('homed', 'idle', 'home-1'), ('orphan', 'x', '')",
		"INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t1', 'own'), ('t2', 'copy'), ('t3', 'gone')",
		"INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at, copied_from) VALUES ('r1', 'p', 't', 'x', 'always', 'm', 'a', ''), ('r2', 'p', 't', 'x', 'session', 'm', 'a', 'home-1')",
		"INSERT INTO worktrees (path, branch, main_repo, created_at) VALUES ('/w', 'b', '/m', 'x')",
		"INSERT INTO monitored_worktree_repositories (main_repo) VALUES ('/m')",
		"INSERT INTO supervised_parks (child, parked_at) VALUES ('c', 'x')",
		"DELETE FROM outpost_outbox",
	}
	for i, key := range []string{"theme", "uiScale", "disabled_plugins", "claude_executable", "projects_directory", "new_session_yolo_x", "tailscale_enabled", "no.such.key", "garden.tender_resume", "editor_executable"} {
		rows = append(rows, setting(lit(key), lit(fmt.Sprint("v", i)), ""), setting(lit(key), "'copied'", "home-1"))
	}
	rows = append(rows, setting("'disabled_plugins'", "NULL", ""), setting(bytesText("theme\xff"), bytesText("\xfe"), ""), setting("'blob'", "X'00'", ""))
	return []scenario{
		wlLate(splitStorage, "home's rows and this machine's", rows...),
		wlLate(splitStorage, "nothing of this machine"),
		wlLate(splitStorage, "a table of settings in the way", "CREATE TABLE settings_home (key TEXT)"),
		wlLate(splitStorage, "an index on a dropped column", "CREATE INDEX odd ON sessions(copied_from)"),
		wlLate(splitStorage, "a view in the way", "CREATE VIEW odd AS SELECT copied_from FROM sessions"),
		wlLate(splitStorage, "no table of approval rules", "DROP TRIGGER IF EXISTS outpost_copy_approval_rule_insert", "DROP TABLE approval_rules"),
		wlLate(splitStorage, "a legacy name that is a view", "DROP TABLE supervised_parks", "CREATE VIEW supervised_parks AS SELECT 1"),
	}
}

func shown(id, view string) string {
	return `{"type":"tile","tile_id":"` + id + `","tile_kind":"markdown","tile_params":"{\"view\":\"` + view + `\"}"}`
}

func pane(id string) string { return `{"type":"pane","pane_id":"` + id + `"}` }

func split(direction string, first, second string) string {
	return `{"type":"split","split_id":"s-` + direction + `","direction":"` + direction + `","ratio":0.3,"children":[` + first + "," + second + "]}"
}

func nested(levels int, leaf string) string {
	var tree strings.Builder
	for i := range levels {
		fmt.Fprintf(&tree, `{"type":"split","split_id":"s%d","direction":"vertical","ratio":0.5,"children":[{"type":"pane","pane_id":"p%d"},`, i, i)
	}
	return tree.String() + leaf + strings.Repeat("]}", levels)
}

func viewDesktop(id, tree, active, focus string) string {
	return desktop(lit(id), "p", id, bytesText(tree), lit(active), bytesText(focus))
}

func viewTileScenarios() []scenario {
	moduleTile := `{"type":"tile","tile_id":"tile-module-about-attn","tile_kind":"module","tile_params":"{\"module\":\"about\",\"screen\":\"attn\"}"}`
	tabbed := `{"type":"tile","tile_id":"tabbed","tile_kind":"markdown","tile_params":"{\"view\":\"sessions\"}","tile_session_id":"s9","show_requests":2,"tabs":[{"id":"a","url":"u1","title":"<t>","pinned":false},{"id":"b","url":"u2","pinned":false}],"tab_shown":1,"wanted_cols":80,"window":{"x":1.5,"y":1e21,"width":100,"height":1e-7}}`
	rows := []string{
		viewDesktop("replaced", split("vertical", shown("t1", "attn"), pane("p1")), "t1", `["t1","p1","t1"]`),
		viewDesktop("already", split("horizontal", shown("t1", "attn"), moduleTile), "t1", `["t1","tile-module-about-attn"]`),
		viewDesktop("emptied", shown("t1", "custom"), "t1", `["t1"]`),
		viewDesktop("nested", split("vertical", split("horizontal", tabbed, pane("p1")), split("horizontal", shown("t2", "pull-requests"), shown("t3", "gone"))), "t3", `["t3","x","t2","tabbed","p1","p1"]`),
		viewDesktop("twice", split("vertical", shown("t1", "attn"), shown("t2", "attn")), "t2", "[]"),
		viewDesktop("kept", split("vertical", pane("view"), pane("p2")), "gone", `["gone", "gone"]`),
		viewDesktop("unshown", split("vertical", `{"type":"tile","tile_id":"m","tile_kind":"markdown","tile_params":"{\"view\":5}"}`, `{"type":"tile","tile_id":"n","tile_kind":"browser","tile_params":"{\"view\":\"attn\"}"}`), "m", "null"),
		viewDesktop("odd params", split("vertical", `{"type":"tile","tile_id":"m","tile_kind":"markdown","tile_params":"{\"VIEW\":\"attn\",\"view\":null,\"x\":1e999}"}`, `{"type":"tile","tile_id":"n","tile_kind":"markdown","tile_params":"{\"view\":\"x\",\"View\":{}}"}`), "m", "[null]"),
		viewDesktop("cased", `{"TYPE":"split","Split_ID":"s","DIRECTION":"vertical","children":[{"type":"pane","pane_id":"a","ratio":0.5},{"type":"tile","tile_id":"old"}],"children":[{"Type":"tile","TILE_ID":"t","tile_kind":"markdown","Tile_Params":"{\"view\":\"attn\"}","ratio":null,"window":{"x":1},"window":{"y":2},"nope":1e999,"accordion":null}],"type":null,"ratio":0,"tabs":null}`, "t", "[]"),
		viewDesktop("columns", `{"type":"split","split_id":"r","direction":"vertical","ratio":0.25,"ratio_locked":true,"ratio_mode":"preferred","children":[`+pane("a")+`,{"type":"split","split_id":"r2","direction":"vertical","ratio":0.5,"children":[{"type":"tile","tile_id":"mid","tile_kind":"markdown","tile_params":"{\"view\":\"x\"}","wanted_cols":90,"wanted_area_cols":200,"accordion":true},`+pane("c")+`]}]}`, "mid", `["mid","c","a"]`),
		viewDesktop("stacked", split("horizontal", shown("top", "x"), split("horizontal", pane("below"), pane("last"))), "top", "[]"),
		viewDesktop("bytes", "{\"type\":\"tile\",\"tile_id\":\"t\xff\",\"tile_kind\":\"markdown\",\"tile_params\":\"{\\\"view\\\":\\\"attn\\\"}\"}", "t", "[\"t\xff\"]"),
		viewDesktop("blank", "   ", "", "[]"),
		viewDesktop("null tree", "null", "\"view\"", "[]"),
		viewDesktop("lone word", `{"type":"pane","pane_id":"view"}`, "view", "[]"),
	}
	found := []scenario{
		wlLate(viewTiles, "views leave", rows...), wlLate(viewTiles, "no desktops"),
		wlLate(viewTiles, "a deep tree", viewDesktop("deep", nested(4000, shown("t", "attn")), "t", "[\"t\"]")),
	}
	for i, tree := range []string{
		`{"view"`, `"view"`, `["view"]`, `5 "view"`, `{"view":1,"type":5}`, `{"view":1,"children":[5]}`, `{"view":1,"children":[[]]}`,
		`{"children":{"a":"view"}}`, `{"ratio":"view"}`, `{"ratio":1e400,"x":"view"}`, `{"show_requests":1.5,"x":"view"}`, `{"tab_shown":1e3,"x":"view"}`,
		`{"wanted_cols":9223372036854775808,"x":"view"}`, `{"wanted_area_cols":"1","x":"view"}`, `{"accordion":1,"x":"view"}`, `{"ratio_locked":"view"}`,
		`{"tabs":[{"pinned":"view"}]}`, `{"tabs":[7],"x":"view"}`, `{"tabs":{},"x":"view"}`, `{"tabs":[{"URL":1}],"x":"view"}`, `{"window":{"x":"view"}}`,
		`{"window":[],"x":"view"}`, `{"window":{"Height":1e999},"x":"view"}`, `{"direction":1,"x":"view"}`, `{"ratio_mode":true,"x":"view"}`,
		`{"tile_session_id":[],"x":"view"}`, `{"children":[{"children":[{"Pane_ID":{}}]}],"x":"view"}`, `{"type":5,"pane_id":6,"x":"view"}`,
		`{"view":1}x`,
	} {
		marked := strings.Replace(tree, `"view"`, `"\"view\""`, 1)
		found = append(found, wlLate(viewTiles, fmt.Sprintf("bad tree %d", i), viewDesktop("d", marked, "", "[]")))
	}
	for i, focus := range []string{"", "x", `{"a":1}`, "[1]", `["a",{}]`, "5", `"a"`, "[\"a\"] x"} {
		found = append(found, wlLate(viewTiles, fmt.Sprintf("bad focus %d", i), viewDesktop("d", shown("t", "attn"), "t", focus)))
	}
	return append(found, wlLate(viewTiles, "desktop without an id", desktop("NULL", "p", "a", `'"\"view\""'`, "''", "'[]'")))
}

func droppedViewRows() []string {
	rows := []string{
		"INSERT INTO views (profile_id, name, version, machine_id) VALUES ('p', 'v', 1, 'm')",
		"INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES ('a1', 'p', 'view', 'v', 'n', 'ready'), ('a2', 'p', 'ask', 'x', 'n', 'ready')",
		"INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (21, 'views/p/v', 'a', '[]', 'x'), (22, 'views/', 'b', '[]', 'x'), (23, 'core/views', 'c', '[]', 'x'), (24, 'views', 'd', '[]', 'x')",
		"CREATE TABLE doc_21 (id TEXT)", "CREATE TABLE doc_21_text (id TEXT)", "CREATE TABLE doc_23 (id TEXT)", "CREATE TABLE doc_24 (id TEXT)",
		"INSERT INTO doc_21 VALUES ('x')",
	}
	return rows
}

func viewFolders(name string, env map[string]string, make func(dir string) error, rows ...string) scenario {
	return scenario{
		name: fmt.Sprintf("late %d %s", droppedViews, name), mode: fmt.Sprintf("to:%d", droppedViews), env: env,
		setup: then(before(droppedViews, rows...), make),
	}
}

func folders(dir string) error {
	for _, name := range []string{"views/p/v", "view-values/p", "kept"} {
		if err := os.MkdirAll(filepath.Join(dir, name), 0o700); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, name, "file"), []byte(name), 0o600); err != nil {
			return err
		}
	}
	return nil
}

func droppedViewScenarios() []scenario {
	own := map[string]string{"ATTN_DATA_DIR": "<dir>/./"}
	return []scenario{
		viewFolders("views and their folders", own, folders, droppedViewRows()...),
		viewFolders("folders of another data folder stay", map[string]string{"ATTN_DATA_DIR": "<tree>"}, folders, droppedViewRows()...),
		viewFolders("data folder that is missing", map[string]string{"ATTN_DATA_DIR": "<dir>/nowhere"}, folders),
		viewFolders("a file where a folder was", own, func(dir string) error {
			return os.WriteFile(filepath.Join(dir, "view-values"), []byte("x"), 0o600)
		}),
		viewFolders("no folders", own, func(string) error { return nil }),
		wlLate(droppedViews, "no table of attachments", "DROP TABLE attachments"),
		wlLate(droppedViews, "no table of documents", "DROP TABLE document_collections"),
		wlLate(droppedViews, "a view named as a table of views", "DROP TABLE view_sends", "CREATE VIEW view_sends AS SELECT 1"),
		wlLate(droppedViews, "documents that are a view", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (21, 'views/p', 'a', '[]', 'x')", "CREATE VIEW doc_21 AS SELECT 1"),
	}
}

func ask(id, session, address, answered string) string {
	return fmt.Sprintf("INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, answered_at, host) VALUES (%s, %s, %s, 's', 'm', 'b', 'c', %s, 'h')", lit(id), lit(session), lit(address), lit(answered))
}

func askDraft(id, generationSQL, draftSQL string) string {
	return fmt.Sprintf("INSERT INTO ask_drafts (ask_id, generation, draft, updated_at) VALUES (%s, %s, %s, '%s')", lit(id), generationSQL, draftSQL, stored)
}

func annotationDraft(session, marksSQL, note string, generation, tombstone int) string {
	return fmt.Sprintf("INSERT INTO session_annotation_drafts (session_id, annotations_json, generation, tombstone_generation, updated_at, note) VALUES (%s, %s, %d, %d, '%s', %s)", lit(session), marksSQL, generation, tombstone, stored, note)
}

func draftScenarios() []scenario {
	who := join(wlCollection(3, "seeds", "[]"), []string{
		wlSession("s1", thisMachine, "", "p1", "/d"), wlSession("s2", thisMachine, "", "", "/d"), wlSession("s<é>", thisMachine, "", "p2", "/d"),
		"INSERT INTO crew_members (member_key, profile_id) VALUES ('mia', 'p3')",
		doc(3, "seeded", `'{"profile_id":"p4"}'`), doc(3, "unowned", "'{}'"),
	})
	rows := append([]string(nil), who...)
	answers := []string{
		`{"generation":3,"b":[1.50, "x", { "y" : "<&>" } ],"a":"\u00e9\/","Generation":1}`,
		"{}", "null", `{"generation":1}`, `{"z":1,"a":2,"z":3,"m":{"k":1,"k":2}}`, ` { "<\u2028>" : "\u2028 é" , "n" : 1e999 , "t":true,"f":null} `,
		"{\"k\xff\":\"v\xfe\",\"s\":\"a\\\"<\\\\\"}", "{\"u\":\"\xe2\x80\xa8\xe2\x80\xa9>&\"}",
		"[1]", "x", "", "{", "5", `"s"`, `{"a":1}x`,
	}
	for i, answer := range answers {
		id := fmt.Sprint("a", i)
		rows = append(rows, ask(id, "s1", "session:s1", ""), askDraft(id, fmt.Sprint(i), bytesText(answer)))
	}
	for id, address := range map[string]string{"by-seed": "seed:seeded", "seed-unowned": "seed:unowned", "seed-gone": "seed:gone", "by-member": "member:mia", "member-gone": "member:gone", "odd": "odd"} {
		rows = append(rows, ask(id, "s<é>", address, ""), askDraft(id, "2", "'{}'"))
	}
	rows = append(rows,
		ask("answered", "s1", "x", "2020"), askDraft("answered", "1", "'{}'"), askDraft("no-ask", "1", "'{}'"),
		ask("no-profile", "s2", "x", ""), askDraft("no-profile", "1", "'{}'"),
		annotationDraft("s1", `' [ {"a" : "<b>"} , 1e999 ] '`, "''", 2, 7),
		annotationDraft("s2", "'[1]'", "'n'", 2, 1),
		annotationDraft("s<é>", "'[]'", `'note "<é>"'`, 9, 1),
		"INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES ('p1', 'chat', 's1', 1, '{}', 'x')",
	)
	found := []scenario{wlLate(drafts, "drafts move", rows...), wlLate(drafts, "no drafts"), wlLate(drafts, "no seeds collection", ask("a", "s", "seed:x", ""), askDraft("a", "1", "'{}'"))}
	for i, marks := range []string{"", "x", "[", "[1]x", "{a:1}", "5", `"é"`, "null", "[]", "[\"\xff\"]", " {\"<\":1e999} "} {
		found = append(found, wlLate(drafts, fmt.Sprintf("annotations %d", i), wlSession("s1", thisMachine, "", "p1", "/d"), annotationDraft("s1", bytesText(marks), "''", 1, 1)))
	}
	broken := func(name string, more ...string) scenario {
		return wlLate(drafts, name, append(append([]string(nil), who...), more...)...)
	}
	return append(found,
		broken("draft already there", ask("a", "s1", "x", ""), askDraft("a", "1", "'{}'"), "INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES ('p1', 'ask', 'a', 1, '{}', 'x')"),
		broken("generation that is no number", ask("a", "s1", "x", ""), askDraft("a", "'many'", "'{}'")),
		broken("annotations without a generation", "ALTER TABLE session_annotation_drafts RENAME TO old", "CREATE TABLE session_annotation_drafts (session_id TEXT, annotations_json TEXT, generation, tombstone_generation, updated_at TEXT, note TEXT)", "INSERT INTO session_annotation_drafts VALUES ('s1', '[]', NULL, 1, 'x', 'n')"),
		broken("annotations without a note", "ALTER TABLE session_annotation_drafts RENAME TO old", "CREATE TABLE session_annotation_drafts (session_id TEXT, annotations_json TEXT, generation, tombstone_generation, updated_at TEXT, note TEXT)", "INSERT INTO session_annotation_drafts VALUES ('s1', '[1]', 1, 1, 'x', NULL)"),
		broken("no table of drafts of asks", "DROP TRIGGER ask_drafts_die_with_their_ask", "DROP TABLE ask_drafts"),
		broken("no table of annotations", "DROP TABLE session_annotation_drafts"),
		broken("no trigger of chats", "DROP TRIGGER chat_drafts_die_with_their_chat"),
		wlLate(drafts, "bad seed fields", wlCollection(3, "seeds", "{")...),
	)
}
