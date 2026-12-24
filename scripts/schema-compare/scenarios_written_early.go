package main

import (
	"encoding/hex"
	"fmt"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/store"
)

const (
	crewRestartRemoved   = 1791667794877795
	outpostsRemoved      = 1791676859283008
	memberFileNames      = 1792096233604386
	labelsSplit          = 1792371295625260
	costPerSource        = 1792435339090792
	answerKind           = 1793388869817139
	crewMembers          = 1793408289794144
	gardenParties        = 1793418267734801
	roleStoppingPoints   = 1793534250941634
	pendingStopping      = 1793536610325282
	codexCostDropped     = 1793553319459747
	pausedSeedsParked    = 1793572036186130
	parkedSeedsIndexed   = 1793603673200737
	seedRemindersMoved   = 1793828999085389
	seedBodiesMoved      = 1794152733866139
	harnessNamed         = 1795338125260106
	codexTerminals       = 1795345861187375
	newSessionAgentNamed = 1795348015053781
)

// upgrading makes a home.db at the version before a migration, with rows for it to read, and runs through it.
func upgrading(version int, name string, run ...[]string) scenario {
	statements := slices.Concat(run...)
	return scenario{
		name: fmt.Sprintf("written early %d: %s", version, name),
		mode: fmt.Sprintf("to:%d", version),
		setup: func(dir string) error {
			db, err := store.OpenDBAtSchemaVersion(filepath.Join(dir, store.HomeDBFileName), version-1)
			if err != nil {
				return err
			}
			defer db.Close()
			db.SetMaxOpenConns(1)
			for _, statement := range slices.Concat([]string{"PRAGMA foreign_keys = OFF"}, statements) {
				if _, err := db.Exec(statement); err != nil {
					return fmt.Errorf("%s: %w", statement, err)
				}
			}
			return nil
		},
	}
}

func each(statements ...string) []string { return statements }

// literal writes a value as SQL: a string as text, bytes as a blob, nil as NULL.
func literal(value any) string {
	switch v := value.(type) {
	case nil:
		return "NULL"
	case string:
		if strings.ContainsRune(v, 0) || strings.ToValidUTF8(v, "") != v {
			return "CAST(x'" + hex.EncodeToString([]byte(v)) + "' AS TEXT)"
		}
		return "'" + strings.ReplaceAll(v, "'", "''") + "'"
	case []byte:
		return "x'" + hex.EncodeToString(v) + "'"
	default:
		return fmt.Sprint(v)
	}
}

func row(table, columns string, values ...any) string {
	written := make([]string, len(values))
	for i, value := range values {
		written[i] = literal(value)
	}
	return "INSERT INTO " + table + " (" + columns + ") VALUES (" + strings.Join(written, ", ") + ")"
}

const (
	createdAt = "2020-03-04T05:06:07.000000008Z"
	updatedAt = "2020-03-05T06:07:08.000000009Z"
)

// declared is a collection and its table, as Go declares one. An empty text is a database from before text fields.
func declared(id int, namespace, collection, fields, text string) []string {
	columns, values := "id, namespace, collection, fields_json, updated_at", []any{id, namespace, collection, fields, updatedAt}
	if text != "" {
		columns, values = columns+", text_json", append(values, text)
	}
	return each(
		row("document_collections", columns, values...),
		fmt.Sprintf("CREATE TABLE doc_%d (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID", id),
	)
}

// documents takes ids and bodies in turn.
func documents(collection int, pairs ...any) []string {
	var found []string
	for i := 0; i < len(pairs); i += 2 {
		found = append(found, row(fmt.Sprintf("doc_%d", collection), "id, body, created_at, updated_at", pairs[i], pairs[i+1], createdAt, updatedAt))
	}
	return found
}

func textIndex(collection int, fields ...string) string {
	columns := []string{"id"}
	for _, field := range fields {
		columns = append(columns, `"f_`+field+`"`)
	}
	return fmt.Sprintf("CREATE VIRTUAL TABLE doc_%d_text USING fts4(%s, created_at, fields_json, notindexed=id, notindexed=created_at, notindexed=fields_json, tokenize=porter)", collection, strings.Join(columns, ", "))
}

func indexed(collection int, id, text, fields string) string {
	return row(fmt.Sprintf("doc_%d_text", collection), "id, \"f_body\", created_at, fields_json", id, text, createdAt, fields)
}

func writtenEarlyScenarios() []scenario {
	return slices.Concat(
		crewRestartScenarios(), outpostScenarios(), memberFileScenarios(), labelScenarios(), costScenarios(),
		answerScenarios(), crewMemberScenarios(), gardenPartyScenarios(), stoppingPointScenarios(), codexCostScenarios(),
		parkedScenarios(), seedMoveScenarios(), harnessScenarios(),
	)
}

func crewRestartScenarios() []scenario {
	v := crewRestartRemoved
	restarts := declared(3, "core/crew", "restart_requests", "[]", "")
	members := declared(7, "core/crew", "members", "[]", "")
	inbox := each()
	for i, item := range [][2]string{{"notice", "crew-restart-"}, {"notice", "crew-restart-alice"}, {"notice", "crew-restar"}, {"notice", "Crew-restart-x"}, {"peer", "crew-restart-bob"}} {
		inbox = append(inbox, row("inbox_items", "id, address, kind, coalesce_key, created_at", fmt.Sprint(i), "a", item[0], item[1], createdAt))
	}
	bodies := documents(7,
		"a", `{"restart":{"at":1},"name":"a","restart":2}`, "b", `{ "restart" : null, "x": 1.50 }`, "c", `{"name":"c"}`,
		"d", `[1,{"restart":1}]`, "e", `null`, "f", []byte(`{"restart":true,"y":"<&>"}`),
	)
	return []scenario{
		upgrading(v, "requests, members and notices", restarts, documents(3, "r", `{}`), members, bodies, inbox),
		upgrading(v, "no collections", inbox),
		upgrading(v, "a damaged member", members, documents(7, "a", `{"restart":1}`, "b", `{"restart":`)),
		upgrading(v, "requests declared without a table", each(row("document_collections", "id, namespace, collection, fields_json, updated_at", 9, "core/crew", "restart_requests", "[]", updatedAt))),
		upgrading(v, "no inbox", members, each("DROP TABLE inbox_items")),
	}
}

func outpostScenarios() []scenario {
	v := outpostsRemoved
	dispatches := declared(4, "core/garden", "dispatches", "[]", "")
	full := `"cwd":"/c","repository_root":"/r","repository_subdir":"s","branch":"b","resume":"x","kept":1`
	return []scenario{
		upgrading(v, "remote and local dispatches", dispatches, each(row("endpoints", "id, name, ssh_target, created_at, updated_at", "e", "n", "s", createdAt, updatedAt)), documents(4,
			"remote", `{"host_kind":"remote","endpoint_id":"e",`+full+`}`,
			"local", `{"host_kind":"local",`+full+`}`,
			"endpoint only", `{"endpoint_id":null,`+full+`}`,
			"null kind", `{"host_kind":null,`+full+`}`,
			"neither", `{ `+full+` }`,
			"twice", `{"host_kind":"local","host_kind":"remote",`+full+`}`,
			"a list", `["remote"]`,
		)),
		upgrading(v, "no dispatches"),
		upgrading(v, "a damaged dispatch", dispatches, documents(4, "a", `{"host_kind":`)),
	}
}

func memberFileScenarios() []scenario {
	v := memberFileNames
	members := declared(7, "core/crew", "members", "[]", "")
	var bodies []string
	for i, path := range []string{
		`"/a/b/letter.md"`, `"letter.md"`, `"/"`, `"////"`, `"a/b///"`, `""`, `null`, `5`, `-5`, `1.5`, `1e100`, `100.0`,
		`9223372036854775807`, `18446744073709551616`, `true`, `{"a":"/x/y"}`, `["/x/y"]`, `"."`, `".."`, `"é/ü<&>"`, `"a\\b"`, "\"/x/\xff\xfe\"",
	} {
		bodies = append(bodies, documents(7, fmt.Sprintf("m%02d", i), `{"home_dir":"/h","charter_path":"/c","letter_path":`+path+`,"letter_file":"old"}`)...)
	}
	return []scenario{
		upgrading(v, "letter paths", members, bodies, documents(7, "none", `{"home_dir":"/h"}`, "list", `[1]`, "blob", []byte(`{"letter_path":"/p/q"}`))),
		upgrading(v, "no members"),
		upgrading(v, "a damaged member", members, documents(7, "a", `{"letter_path":`)),
		upgrading(v, "a member without an id", each(
			row("document_collections", "id, namespace, collection, fields_json, updated_at", 7, "core/crew", "members", "[]", updatedAt),
			"CREATE TABLE doc_7 (id TEXT, body TEXT)",
			row("doc_7", "id, body", nil, `{"letter_path":"/a"}`),
		)),
	}
}

func labelScenarios() []scenario {
	v := labelsSplit
	session := func(id, label, directory, agent any) string {
		return row("sessions", "id, label, directory, agent, state_since, state_updated_at, last_seen", id, label, directory, agent, createdAt, createdAt, createdAt)
	}
	long := strings.Repeat("é", 46) + "-_. \ttail"
	labels := [][2]any{
		{"attn", "/p/attn"}, {" attn\t", "/p/attn"}, {"\u00a0attn\u2003", "/p/attn/"}, {"\u0085\u3000attn\u1680\u2028", "/p/attn"}, {"\u200battn", "/p/attn"},
		{"Attn", "/p/attn"}, {"my work", "/p/attn"}, {"", "/p/attn"}, {"   ", "/p/attn"},
		{long, "/p/" + long}, {strings.Repeat("é", 46), "/p/" + long}, {strings.Repeat("é", 46) + "-_", "/p/" + long},
		{strings.Repeat("z", 48), "/p/" + strings.Repeat("z", 49)}, {strings.Repeat("z", 48), "/p/" + strings.Repeat("z", 48)}, {strings.Repeat("z", 47), "/p/" + strings.Repeat("z", 49)},
		{"abc123", "/p/x"}, {"s-abc123", "/p/x"}, {"abcdef", "/p/x"}, {"s-abcdef", "/p/x"}, {"deadbeef99", "/p/x"}, {"ABC-12", "/p/x"}, {"A1-0", "/p/x"},
		{"01234567-89ab-cdef-0123", "/p/x"}, {" abc123 ", "/p/x"}, {"abc123\nmore", "/p/x"}, {"abc12\u0663", "/p/x"},
		{"by id", ""}, {"l26", ""}, {"l27", "."}, {"l28", "/"}, {"l29", "///"}, {"..", "a/.."},
		{"bad\xff", "/p/bad\xff"}, {"bad\ufffd", "/p/bad\xff"}, {"\xc2", "/p/x"}, {strings.Repeat("\xff", 48), "/p/" + strings.Repeat("\xff", 49)},
		{[]byte("blob"), "/p/blob"}, {"blobdir", []byte("/p/blobdir")}, {42, "/p/42"},
	}
	var rows []string
	for i, labelled := range labels {
		rows = append(rows, session(fmt.Sprintf("l%d", i), labelled[0], labelled[1], "claude"))
	}
	return []scenario{
		upgrading(v, "labels", rows, each(session("shell", "attn", "/p/attn", "shell"), session([]byte("blob id"), "x", "/p/x", "codex"))),
		upgrading(v, "no sessions"),
		upgrading(v, "a session without an id", each(session("a", "x", "/x", "codex"), session(nil, "y", "/y", "codex"))),
		upgrading(v, "a column already there", each("ALTER TABLE sessions ADD COLUMN harness_title TEXT", session("a", "x", "/x", "codex"))),
	}
}

func costScenarios() []scenario {
	v := costPerSource
	session := func(id, cost any) string {
		return row("sessions", "id, user_label, directory, session_cost_json, state_since, state_updated_at, last_seen", id, "l", "/d", cost, createdAt, createdAt, createdAt)
	}
	usage := `{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3,"cache_write_5m_input_tokens":4,"cache_write_1h_input_tokens":5,"unclassified_cache_write_tokens":6,"reported_cost_usd":0.1}`
	converted := []string{
		`{}`, `null`, "  ", "\n\t", " null ", `{"initialized":true}`, `{"initialized":true,"cursor":"c"}`, `{"cursor":"c"}`,
		`{"initialized":true,"cursor":"c","sources":{}}`, `{"initialized":true,"cursor":"c","sources":{"b":{"cursor":"2"},"a":{},"z":null}}`,
		`{"usage_unavailable":true,"sources":{"_legacy":{"cursor":"replaced"}}}`, `{"measurement_incomplete":true,"finalized":["b","a","b",null]}`,
		`{"ledger":{"agent|m":` + usage + `,"m2":` + usage + `," guardian | m3 |long-context|fast":{"input_tokens":1},"|m4":null,"agent|m":{"output_tokens":9}}}`,
		`{"ledger":{"agent|m":{"input_tokens":1},"m":{"input_tokens":2}," agent |m ":{"input_tokens":3}}}`,
		`{"observations":{"o":{"observation_id":"o","model":"m","purpose":"p","fast_mode":true,"usage":` + usage + `},"n":null,"e":{}}}`,
		`{"ledger":{},"observations":{},"finalized":[]}`, `{"ledger":null,"observations":null,"finalized":null,"sources":null,"initialized":null,"cursor":null}`,
		`{"INITIALIZED":true,"Cursor":"C","USAGE_unavailable":true,"Sources":{"A":{"CURSOR":"1"}},"Finalized":["f"]}`,
		`{"cursor":"first","cursor":"second","initialized":true,"initialized":false,"usage_unavailable":true}`,
		`{"sources":{"a":{"cursor":"1"}},"sources":{"b":{"cursor":"2"}}}`, `{"sources":{"a":{"cursor":"1"}},"sources":null,"initialized":true,"cursor":"c"}`,
		`{"ledger":{"m":{"input_tokens":1,"output_tokens":2}},"ledger":{"m":{"input_tokens":3}}}`,
		`{"observations":{"o":{"model":"m","usage":{"input_tokens":1},"usage":{"output_tokens":2}}}}`,
		`{"finalized":["a","b","c"],"finalized":[null,null]}`, `{"finalized":["a","b"],"finalized":["c"],"finalized":[null,null]}`,
		`{"finalized":["<a>&\u2028\u2029\u007f\b\f\u0001\ud800"],"usage_unavailable":false,"unknown":{"deep":[1e999]}}`,
		"{\"cursor\":\"bad\xff\",\"initialized\":true}", `{"ſources":{"a":{"cursor":"long s"}},"\u212aey":1}`,
		`{"ledger":{"m":{"reported_cost_usd":1e21,"input_tokens":-9223372036854775808}},"observations":{"o":{"usage":{"reported_cost_usd":1e-7}}}}`,
		`{"ledger":{"m":{"reported_cost_usd":-0.0},"n":{"reported_cost_usd":123456789.125}}}`,
	}
	var rows []string
	for i, cost := range converted {
		rows = append(rows, session(fmt.Sprintf("s%02d", i), cost))
	}
	found := []scenario{upgrading(v, "costs that convert", rows, each(session("none", ""), session("blob", []byte(`{"cursor":"b","initialized":true}`))))}
	for i, cost := range []any{
		`{`, `[]`, `"text"`, `7`, 7, 1.5, `{} x`, `{"initialized":1}`, `{"cursor":5}`, `{"sources":[]}`, `{"sources":{"a":5}}`,
		`{"sources":{"a":{"cursor":false}}}`, `{"ledger":{"m":{"input_tokens":1.5}}}`, `{"ledger":{"m":{"input_tokens":1e3}}}`,
		`{"ledger":{"m":{"input_tokens":9223372036854775808}}}`, `{"ledger":{"m":{"input_tokens":"1"}}}`, `{"ledger":[1]}`, `{"ledger":{"m":true}}`,
		`{"observations":{"o":{"model":1}}}`, `{"observations":{"o":{"usage":[]}}}`, `{"finalized":{}}`, `{"finalized":["a",1]}`,
		`{"ledger":{"m":{"reported_cost_usd":1e999}}}`, `{"cursor":"a\qb"}`, "{\"cursor\":\"a\tb\"}", `{"initialized":tru}`, `{"initialized":-}`,
		`{"cursor":5,"initialized":"x"}`, strings.Repeat("[", 10001),
	} {
		found = append(found, upgrading(v, fmt.Sprintf("refused cost %d", i), each(session("good", `{"cursor":"c"}`), session("bad", cost))))
	}
	return found
}

func answerScenarios() []scenario {
	v := answerKind
	notes := declared(5, "core/garden", "notes", "[]", `["body"]`)
	said := "🙋 The user answered: yes"
	var rows []string
	for i, note := range []string{
		`{"kind":"note","body":"` + said + `"}`, `{"kind":"note","body":"` + said + `","author_session":"","author_member":null}`,
		`{"kind":"note","body":"` + said + `","author_session":"s"}`, `{"kind":"note","body":"` + said + `","author_member":"m"}`,
		`{"kind":"handoff","body":"` + said + `"}`, `{"kind":"note","body":"then ` + said + `"}`, `{"kind":"note"}`, `[]`,
	} {
		id := fmt.Sprintf("n%d", i)
		rows = append(rows, documents(5, id, note)...)
		rows = append(rows, indexed(5, id, said, `{"kind":"note","seed":"x"}`))
	}
	return []scenario{
		upgrading(v, "indexed notes", notes, each(textIndex(5, "body")), rows),
		upgrading(v, "notes without an index", notes, documents(5, "a", `{"kind":"note","body":"`+said+`"}`)),
		upgrading(v, "no notes"),
		upgrading(v, "a damaged note", notes, documents(5, "a", `{`)),
	}
}

func crewMemberScenarios() []scenario {
	v := crewMembers
	member := func(key, profile any) string { return row("crew_profiles", "member_id, profile_id", key, profile) }
	long := strings.Repeat("a", 39)
	var keys []string
	for _, key := range []string{
		"alice", "Alice", "ALICE-2", "bob", "chief", "Chief-crew", "attn", "user", "you", "x-abc123", "X-abc123-crew", "1st", "has space", "-lead", "émile", "\xffz",
		long + "b", "A" + long[1:] + "b", long, "A" + long[1:], long + "cc", "A" + long[1:] + "cc", "é" + long, "É" + long, "kelvin", "Kelvin",
	} {
		keys = append(keys, member(key, "p1"))
	}
	keys = append(keys, member("alice-there", "p2"), member("Alice-there", "p3"), member("Bob-b", []byte("p1")))
	session := func(id, closed string) string {
		return row("sessions", "id, user_label, directory, closed_at", id, "l", "/d", closed)
	}
	review := each("INSERT OR REPLACE INTO profile_migration (id, schema_version, phase) VALUES (1, 1, 'launch_required')")
	members := declared(7, "core/crew", "members", "[]", "[]")
	bindings := documents(7,
		"alice", `{"binding_session":"open"}`, "bob", `{"binding_session":"closed"}`, "chief", `{"binding_session":"missing"}`,
		"attn", `{"binding_session":""}`, "user", `{"binding_session":null}`, "you", `{}`, "1st", `{"binding_session":17}`, "nobody", `{"binding_session":"other"}`,
	)
	sessions := each(session("open", ""), session("closed", createdAt), session("17", ""), session("other", ""))
	return []scenario{
		upgrading(v, "names and bindings", review, keys, members, bindings, sessions),
		upgrading(v, "no members collection", keys, sessions),
		upgrading(v, "no members"),
		upgrading(v, "a member without a key", each(member("a", "p"), member(nil, "p"))),
		upgrading(v, "a damaged binding", keys, members, documents(7, "a", `{`)),
		upgrading(v, "an index already there", each(member("a-b", "p"), "CREATE INDEX idx_sessions_member_key ON sessions(id)")),
	}
}

func gardenPartyScenarios() []scenario {
	v := gardenParties
	member := func(key, profile, name string) string {
		return row("crew_members", "member_key, profile_id, name", key, profile, name)
	}
	session := func(id, profile, key string) string {
		return row("sessions", "id, user_label, directory, profile_id, member_key", id, "l", "/d", profile, key)
	}
	run := func(id, seed string) string {
		return row("automation_runs", "id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, seed_id",
			id, 1, id, 1, "{}", "delivered", "", "", createdAt, updatedAt, seed)
	}
	operation := func(id, profile, session, member, tenderSession string) string {
		return row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id, handover_tender_member, handover_tender_session",
			id, id, "{}", "done", "done", session, createdAt, updatedAt, profile, member, tenderSession)
	}
	parties := each(
		member("alice", "p1", "Alicia"), member("bob", "p1", " BOB the B "), member("carol", "p2", ""), member("Bad Key", "p1", "bad"), member("dan", "p1", "Δan"),
		session("s1", "p1", "alice"), session("s2", "p2", ""), session("s3", "p1", "Not A Key"),
		run("r1", "auto"), run("r2", "auto-planted"), run("r3", ""),
	)
	handovers := each(
		operation("h1", "p1", "s1", "alicia", ""), operation("h2", "", "s1", "Bob the b", ""), operation("h3", "p1", "s1", "ghost", "s1"),
		operation("h4", "p1", "", "", " s1 "), operation("h5", "", "s9", "carol", "s9"), operation("h6", "p2", "", " ", " "), operation("h7", "p1", "", "", ""),
		operation("h8", "p1", "", "attn", ""),
	)
	seeds := declared(1, "core/garden", "seeds", "[]", "[]")
	notes := declared(2, "core/garden", "notes", "[]", "[]")
	dispatches := declared(3, "core/garden", "dispatches", "[]", "[]")
	seed := func(id, rest string) []string { return documents(1, id, `{"id":"`+id+`","profile_id":"p1",`+rest+`}`) }
	seedRows := slices.Concat(
		seed("planted", `"planter_member":"ALICIA","planter_session":"s2","tender_member":"bob","tender_session":"s2"`),
		seed("by-session", `"planter_session":" s1 ","tender_session":"s2"`),
		seed("by-attn", `"planter_member":" attn ","tender_session":" "`),
		seed("by-user", `"planter_member":"nobody","planter_session":""`),
		seed("auto", `"title":"t"`),
		seed("auto-planted", `"planter_session":"s2"`),
		seed("claimed", `"tender_member":"Ghost \"q\" <é>\u0001","tender_session":"s1"`),
		seed("claimed-too", `"tender_member":"carol"`),
		seed("odd-types", `"planter_member":5,"planter_session":["s1"],"tender_member":{"a":1},"harvest_when":"soon","check_results":[1]`),
		seed("conditions", `"harvest_when":{"set_by_member":"alicia","set_by_session":"s2","kind":"k"},"check_results":{"a":{"report":{"by_member":"dan"},"verdict":{"by_session":"s2"}},"b":{"report":null,"verdict":"v"},"c":null,"d":7,"e":{}}`),
		seed("greek", `"planter_member":"δAN"`),
		seed("numbers", `"n":[1.0,-0,-0.0,1e21,1e20,1e-7,0.000001,12345678901234567890,9007199254740993,1.5E+3,100,3.14]`),
		seed("strings", "\"s\":\"<&>\\u2028\\u2029\\u007f\\/\\b\\f\\ud800\\ud83d\\ude00\",\"bad\":\"\xff\xc2\",\"é<\":null,\"deep\":{\"z\":1,\"a\":[{}],\"a\":[true,false,null]}"),
		seed("repeated", `"planter_member":"alicia","planter_member":"bob","planter":"old","tender":"kept"`),
		documents(1, "bare", `{}`, "blob", []byte(`{"id":"blob","profile_id":"p2","planter_member":"carol"}`), "no-profile", `{"id":"no-profile","planter_member":"alicia"}`),
	)
	noteRows := documents(2,
		"n1", `{"seed":"planted","author_member":"alicia","author_session":"s2"}`, "n2", `{"seed":"missing","author_member":"alicia","author_session":"s2"}`,
		"n3", `{"seed":"planted","author":null,"author_member":"alicia"}`, "n4", `{}`, "n5", `{ "seed": 4, "x": 1.50 }`,
	)
	dispatchRows := documents(3,
		"d1", `{"crown":"planted","dispatcher_member":"alicia","dispatcher_session":"s2"}`, "d2", `{"crown":"missing","dispatcher_member":"carol","dispatcher_session":"s2"}`,
		"d3", `{"dispatcher_member":"","dispatcher_session":""}`, "d4", `{"dispatcher_member":null}`, "d5", `{ "crown": "planted" }`, "d6", `null`,
		"d7", `{"dispatcher_session":"s1"}`, "d8", `{"dispatcher_member":" ","dispatcher_session":" "}`,
	)
	found := []scenario{
		upgrading(v, "everything", parties, handovers, seeds, seedRows, notes, noteRows, dispatches, dispatchRows),
		upgrading(v, "no garden", parties, handovers),
		upgrading(v, "notes and dispatches without seeds", parties, notes, noteRows, dispatches, dispatchRows),
		upgrading(v, "a claim without notes", parties, seeds, seed("claimed", `"tender_member":"ghost"`), seed("later", `"tender_member":"ghost"`)),
		upgrading(v, "a member without a key", parties, each(row("crew_members", "member_key, profile_id, name", nil, "p1", "n"))),
		upgrading(v, "a session without an id", each(row("sessions", "id, user_label, directory", nil, "l", "/d"))),
		upgrading(v, "an operation without an id", each(row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, handover_tender_member",
			nil, "o", "{}", "done", "done", "s", createdAt, updatedAt, "m"))),
	}
	for i, body := range []any{
		`{`, `[1]`, `"s"`, `5`, `true`, `{"a":1e999}`, `{"a":[{"b":-1e999}]}`, "", `{"a":01}`, `{"a":1,}`, []byte{0xff}, strings.Repeat(`{"a":`, 10001),
	} {
		found = append(found, upgrading(v, fmt.Sprintf("refused note %d", i), parties, notes, documents(2, "good", `{}`, "zbad", body)))
	}
	return found
}

func revision(number int, config any) string {
	return row("delegation_preference_revisions", "revision, config, created_at", number, config, createdAt)
}

func operationResolved(id, resolved any) string {
	return row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, resolved_preferences",
		id, fmt.Sprint(id), "{}", "done", "done", "s", createdAt, updatedAt, resolved)
}

var foldable = []string{
	`{"instructions":"do","stopping_point":"a PR"}`, `{"instructions":" \n do \t","stopping_point":" \u00a0a PR "}`, `{"stopping_point":"a PR"}`,
	`{"stopping_point":"  "}`, `{"stopping_point":""}`, `{"stopping_point":null,"instructions":7}`, `{"stopping_point":"  ","instructions":7}`,
	`{"instructions":null,"stopping_point":"x"}`, `{"Stopping_point":"x","instructions":"y"}`, `{"stopping_point":"a","stopping_point":"b"}`,
	`{ "z" : 1.50 , "a" : [ 1e999 , { "k" : "<&>\u2028" , "k" : 2 } ] , "stopping_point" : "<done>&\u2029" , "é" : "\/\u0041\ud800" }`,
	"{\"instructions\":\"bad\xff\",\"stopping_point\":\"p\",\"raw\":\"\xff<\"}",
}

var refusedFolds = []string{
	`{`, `[]`, `"s"`, `5`, `{"stopping_point":5}`, `{"stopping_point":{}}`, `{"stopping_point":"p","instructions":[]}`, `{"a":}`,
}

func stoppingPointScenarios() []scenario {
	var revisions []string
	for i, role := range foldable {
		revisions = append(revisions, revision(i+1, `{"roles":[`+role+`,null,{"name":"kept"}],"other":{"b":1, "a":"<"}}`))
	}
	for i, config := range []string{`{}`, `null`, `{"roles":null}`, `{"roles":[]}`, `{ "roles" : [ {} ] , "b":1}`, `{"Roles":[{"stopping_point":"p"}]}`,
		`{"roles":[{"stopping_point":"p"}],"roles":[{"name":"last"}]}`, `{"roles":[null,null]}`} {
		revisions = append(revisions, revision(100+i, config))
	}
	found := []scenario{upgrading(roleStoppingPoints, "roles", revisions), upgrading(roleStoppingPoints, "no revisions")}
	refused := []any{`{`, `[]`, "", `{"roles":{}}`, `{"roles":5}`, `{"roles":[5]}`, `{"roles":[[]]}`, []byte{0xff}}
	for _, role := range refusedFolds {
		refused = append(refused, `{"roles":[`+role+`]}`)
	}
	for i, config := range refused {
		found = append(found, upgrading(roleStoppingPoints, fmt.Sprintf("refused config %d", i), each(revision(1, `{}`), revision(2, config))))
	}

	var operations []string
	for i, resolved := range foldable {
		operations = append(operations, operationResolved(fmt.Sprintf("o%02d", i), resolved))
	}
	v := pendingStopping
	operations = append(operations, operationResolved("kept", `{ "b":1, "a":2 }`), operationResolved("null", `null`), operationResolved("none", ""))
	latest := each(revision(3, `{"roles":[]}`), revision(9, `{"latest": "<kept as it is>"}`))
	found = append(found,
		upgrading(v, "operations and preferences", operations, latest),
		upgrading(v, "no preferences", operations),
		upgrading(v, "a blob of preferences", each(revision(1, []byte{0xff, 0x00}))),
		upgrading(v, "the last revision number", each(revision(9223372036854775807, `{}`))),
		upgrading(v, "preferences without a number", each(
			"ALTER TABLE delegation_preference_revisions RENAME TO kept",
			"CREATE TABLE delegation_preference_revisions (revision INTEGER, parent INTEGER, restores INTEGER, config TEXT, origin TEXT, message TEXT, created_at TEXT)",
			row("delegation_preference_revisions", "revision, config", "x", "{}"),
		)),
		upgrading(v, "an operation without an id", each(operationResolved(nil, `{}`))),
	)
	for i, resolved := range refusedFolds {
		found = append(found, upgrading(v, fmt.Sprintf("refused operation %d", i), each(operationResolved("a", `{"stopping_point":"p"}`), operationResolved("b", resolved))))
	}
	return found
}

func codexCostScenarios() []scenario {
	v := codexCostDropped
	cost := func(id, cost any) string {
		return row("session_runtime", "session_id, session_cost_json", id, cost)
	}
	var rows []string
	for i, state := range []string{
		`{"initialized":true,"sources":{"a":{"cursor":"c","observations":{"codex:1":1,"claude:2":{ "u" : "<" },"native:x:codex:3":2,"native:codex:4":3,"native::codex:":4},"finalized":["codex:1","k<",null,"native:y:codex:2"]}}}`,
		`{"sources":{"a":{"observations":{"codex:1":1},"finalized":["codex:1"]},"b":null,"c":{},"d":{"observations":null,"finalized":null}},"z":1.50,"a":"<codex:>"}`,
		`{"sources":{"a":{"observations":{},"finalized":[]},"b":{"finalized":["codex:x"]}}}`,
		`{"sources":{"a":{"observations":{"claude:1":1},"finalized":["claude:1"]}},"note":"codex:"}`,
		`{"Sources":{"a":{"finalized":["codex:x"]}}}`, `{"sources":null,"x":"codex:"}`, `{"ledger":{"codex:":1}}`,
		`{"sources":{"a":{"finalized":["codex:x"]}},"sources":{"b":{"finalized":["codex:y","kept"]}}}`,
		`{ "sources" : { "a" : { "finalized" : [ "CODEX:x" , "Codex:y" ] } } }`,
		"{\"sources\":{\"a\":{\"finalized\":[\"codex:x\",\"bad\xff\"],\"raw\":\"\xff\"}}}",
	} {
		rows = append(rows, cost(fmt.Sprintf("s%02d", i), state))
	}
	found := []scenario{upgrading(v, "observations", rows, each(cost("none", ""), cost("other", "not json"), cost("blob", []byte(`{"sources":{"a":{"finalized":["codex:b"]}}}`))))}
	found = append(found, upgrading(v, "a session without an id", each(cost(nil, `{"x":"codex:"}`))))
	for i, state := range []any{
		`codex:`, `["codex:"]`, `{"sources":["codex:"]}`, `{"sources":{"codex:":5}}`, `{"sources":{"a":{"observations":["codex:"]}}}`,
		`{"sources":{"a":{"finalized":"codex:"}}}`, `{"sources":{"a":{"finalized":[1,"codex:"]}}}`, `{"x":"codex:",}`, `{"sources":{"":5},"x":"codex:"}`,
	} {
		found = append(found, upgrading(v, fmt.Sprintf("refused cost %d", i), each(cost("good", `{"sources":{"a":{"finalized":["codex:x"]}}}`), cost("zbad", state))))
	}
	return found
}

func parkedScenarios() []scenario {
	seeds := declared(1, "core/garden", "seeds", "[]", `["body"]`)
	var rows, entries []string
	for i, seed := range []string{`{"status":"dormant","z":1.50}`, `{"status":"Dormant"}`, `{"status":"growing"}`, `{}`, `{"status":null}`, `["dormant"]`, `{ "status" : "dormant" }`} {
		id := fmt.Sprintf("s%d", i)
		rows = append(rows, documents(1, id, seed)...)
		entries = append(entries, indexed(1, id, "words", seed))
	}
	var found []scenario
	for _, v := range []int{pausedSeedsParked, parkedSeedsIndexed} {
		found = append(found,
			upgrading(v, "indexed seeds", seeds, rows, each(textIndex(1, "body")), entries),
			upgrading(v, "seeds without an index", seeds, rows),
			upgrading(v, "no seeds"),
		)
	}
	return append(found,
		upgrading(pausedSeedsParked, "a damaged seed", seeds, documents(1, "a", `{`)),
		upgrading(parkedSeedsIndexed, "a damaged entry", seeds, each(textIndex(1, "body"), indexed(1, "a", "w", `{`))),
	)
}

func seedMoveScenarios() []scenario {
	v := seedRemindersMoved
	seeds := declared(1, "core/garden", "seeds", "[]", "[]")
	found := []scenario{
		upgrading(v, "reminders", seeds, documents(1,
			"a", `{"reminder":"look","remind_at":1700000000,"x":1.50}`, "b", `{"reminder":7,"remind_at":"12"}`, "c", `{"reminder":{"a":1},"remind_at":1.5}`,
			"d", `{"reminder":null,"remind_at":1}`, "e", `{"remind_at":1}`, "f", `{}`, "g", `{"reminder":"r","remind_at":"soon"}`,
		)),
		upgrading(v, "no seeds"),
		upgrading(v, "a reminder without a time", seeds, documents(1, "a", `{"reminder":"r"}`)),
		upgrading(v, "a damaged seed", seeds, documents(1, "a", `{`)),
		upgrading(v, "reminders already there", each("CREATE TABLE seed_reminders (x)")),
	}

	v = seedBodiesMoved
	fields := `[{"name":"status","type":"string"},{"name":"rank","type":"number"},{"name":"done","type":"bool"},{"name":"absent","type":"string"}]`
	indexedSeeds := slices.Concat(declared(1, "core/garden", "seeds", fields, `["title","body"]`), each(textIndex(1, "title", "body")))
	bare := declared(1, "core/garden", "seeds", "null", "[]")
	seed := documents(1, "good", `{"title":"Running gardens","body":"The <gardeners> are running & digging","status":"<open>","rank":2}`)
	moved := documents(1,
		"empty", `{}`, "null", `null`, "null-body", `{"title":null,"body":null,"status":null}`, "cased", `{"Title":"t","BODY":"upper","status":5}`,
		"twice", `{"body":"first","body":"second"}`, "then-null", `{"body":"first","Body":null}`,
		"escapes", `{"title":"<&>","body":"\u0000\u001f\u007f\u2028\u2029\ud800\/\b\f\"\\é🌱","status":"\u0041"}`,
		"bytes", "{\"title\":\"t\xff\",\"body\":\"b\xff\xc2\",\"status\":\"s\xff\"}",
		"words", `{"title":"CamelCase snake_case URLs v1.2 日本語テキスト","body":"naïve façades were running"}`,
		"long-s", `{"body":"x","ſtatus":"s"}`,
	)
	found = append(found,
		upgrading(v, "bodies", indexedSeeds, seed, moved),
		upgrading(v, "bodies of seeds without text", bare, seed, moved),
		upgrading(v, "no seeds collection"),
		upgrading(v, "no seeds in the collection", indexedSeeds),
		upgrading(v, "a declaration without fields", declared(1, "core/garden", "seeds", "", "[]")),
		upgrading(v, "damaged fields", declared(1, "core/garden", "seeds", "[{", "[]"), seed),
		upgrading(v, "damaged text", declared(1, "core/garden", "seeds", "[]", "{"), seed),
		upgrading(v, "bodies already there", indexedSeeds, declared(9, "core/garden", "seed_bodies", "null", "[]")),
		upgrading(v, "a seed that is a blob", indexedSeeds, documents(1, "a", []byte(`{"title":"t","body":"b"}`))),
		upgrading(v, "text without an index", declared(1, "core/garden", "seeds", "[]", `["title"]`), seed),
	)
	for i, body := range []string{`{`, `[]`, `"s"`, `7`, `{"body":5}`, `{"body":["x"]}`, `{"BODY":{}}`, `{"title":5}`, `{"title":["t"],"body":"b"}`, `{"body":1,"body":"x"}`} {
		found = append(found, upgrading(v, fmt.Sprintf("refused seed %d", i), bare, seed, documents(1, "zbad", body)))
	}
	return found
}

func harnessScenarios() []scenario {
	v := harnessNamed
	members := declared(7, "core/crew", "members", "[]", "[]")
	agents := documents(7,
		"blank", `{"agent":""}`, "spaces", `{"agent":"   "}`, "tab", `{"agent":"\t"}`, "null", `{"agent":null}`, "missing", `{"x":1.50}`, "codex", `{"agent":"codex"}`,
		"number", `{"agent":0}`, "chief", `{}`, "list", `[]`,
	)
	chief := each(row("profiles", "id, name, created_at, chief_member", "p", "n", createdAt, "chief"), row("profiles", "id, name, created_at", "q", "m", createdAt))
	setting := func(key string, value any) []string { return each(row("settings", "key, value", key, value)) }
	copied := func(key, value string) []string {
		return each(
			"DROP TRIGGER refuse_copied_settings_insert",
			row("settings", "key, value, copied_from", key, value, "elsewhere"),
			`CREATE TRIGGER refuse_copied_settings_insert BEFORE INSERT ON settings
WHEN (NEW.copied_from != '' OR EXISTS (SELECT 1 FROM settings WHERE key = NEW.key AND copied_from != ''))
BEGIN
  SELECT attn_require_copy_applier('settings', NEW.key);
END`,
		)
	}
	found := []scenario{
		upgrading(v, "members", members, agents, chief),
		upgrading(v, "a damaged member", members, documents(7, "a", `{`)),
		upgrading(v, "damaged fields", declared(7, "core/crew", "members", "{", "[]")),
	}
	for _, next := range []struct {
		version int
		key     string
	}{{harnessNamed, "garden.advisor"}, {newSessionAgentNamed, "new_session_agent"}} {
		other := declared(2, "a", "b", "[]", "[]")
		found = append(found,
			upgrading(next.version, "a used home", other),
			upgrading(next.version, "an unused home"),
			upgrading(next.version, "a blank setting", other, setting(next.key, "  ")),
			upgrading(next.version, "a null setting", other, setting(next.key, nil)),
			upgrading(next.version, "a chosen setting", other, setting(next.key, "mine")),
			upgrading(next.version, "a copied setting", other, copied(next.key, "")),
		)
	}

	v = codexTerminals
	session := func(id string, profile any) string {
		return row("sessions", "id, user_label, directory, profile_id", id, "l", "/d", profile)
	}
	return append(found,
		upgrading(v, "profiles", each(session("a", "p1"), session("b", "p1"), session("c", "p2"), session("d", ""), session("e", "é\xff"), session("f", []byte("p3")), session("g", 7),
			row("adapter_terminals", "terminal_id, owner", "codex-server-f64551fc", "someone"))),
		upgrading(v, "no profiles"),
	)
}
