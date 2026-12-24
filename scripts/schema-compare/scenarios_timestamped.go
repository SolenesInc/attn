package main

import (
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

func timestampedScenarios() []scenario {
	return slices.Concat(
		crewRestartScenarios(), outpostScenarios(), memberFileScenarios(), labelScenarios(), costScenarios(),
		answerScenarios(), crewMemberScenarios(), gardenPartyScenarios(), stoppingPointScenarios(), codexCostScenarios(),
		parkedScenarios(), seedMoveScenarios(), harnessScenarios(),
		modelNameScenarios(), gardenBackfillScenarios(), machineScenarios(), folderScenarios(), waitScenarios(),
		queueScenarios(), renameScenarios(), activityScenarios(), alignScenarios(), locationScenarios(), splitScenarios(), rekeyScenarios(), damagedScenarios(),
		viewTileScenarios(), droppedViewScenarios(), draftScenarios(),
	)
}

func crewRestartScenarios() []scenario {
	v := crewRestartRemoved
	restarts := declared(3, "core/crew", "restart_requests", "[]", "")
	members := declared(7, "core/crew", "members", "[]", "")
	inbox := []string{}
	for i, item := range [][2]string{{"notice", "crew-restart-"}, {"notice", "crew-restart-alice"}, {"notice", "crew-restar"}, {"notice", "Crew-restart-x"}, {"peer", "crew-restart-bob"}} {
		inbox = append(inbox, row("inbox_items", "id, address, kind, coalesce_key, created_at", fmt.Sprint(i), "a", item[0], item[1], createdAt))
	}
	bodies := documents(7,
		"a", `{"restart":{"at":1},"name":"a","restart":2}`, "b", `{ "restart" : null, "x": 1.50 }`, "c", `{"name":"c"}`,
		"d", `[1,{"restart":1}]`, "e", `null`, "f", []byte(`{"restart":true,"y":"<&>"}`),
	)
	return []scenario{
		upgrading(v, "requests, members and notices", slices.Concat(restarts, documents(3, "r", `{}`), members, bodies, inbox)...),
		upgrading(v, "no collections", inbox...),
		upgrading(v, "a damaged member", slices.Concat(members, documents(7, "a", `{"restart":1}`, "b", `{"restart":`))...),
		upgrading(v, "requests declared without a table", row("document_collections", "id, namespace, collection, fields_json, updated_at", 9, "core/crew", "restart_requests", "[]", updatedAt)),
		upgrading(v, "no inbox", slices.Concat(members, []string{"DROP TABLE inbox_items"})...),
	}
}

func outpostScenarios() []scenario {
	v := outpostsRemoved
	dispatches := declared(4, "core/garden", "dispatches", "[]", "")
	full := `"cwd":"/c","repository_root":"/r","repository_subdir":"s","branch":"b","resume":"x","kept":1`
	return []scenario{
		upgrading(v, "remote and local dispatches", slices.Concat(dispatches, []string{row("endpoints", "id, name, ssh_target, created_at, updated_at", "e", "n", "s", createdAt, updatedAt)}, documents(4,
			"remote", `{"host_kind":"remote","endpoint_id":"e",`+full+`}`,
			"local", `{"host_kind":"local",`+full+`}`,
			"endpoint only", `{"endpoint_id":null,`+full+`}`,
			"null kind", `{"host_kind":null,`+full+`}`,
			"neither", `{ `+full+` }`,
			"twice", `{"host_kind":"local","host_kind":"remote",`+full+`}`,
			"a list", `["remote"]`,
		))...),
		upgrading(v, "no dispatches"),
		upgrading(v, "a damaged dispatch", slices.Concat(dispatches, documents(4, "a", `{"host_kind":`))...),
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
		upgrading(v, "letter paths", slices.Concat(members, bodies, documents(7, "none", `{"home_dir":"/h"}`, "list", `[1]`, "blob", []byte(`{"letter_path":"/p/q"}`)))...),
		upgrading(v, "no members"),
		upgrading(v, "a damaged member", slices.Concat(members, documents(7, "a", `{"letter_path":`))...),
		upgrading(v, "a member without an id", row("document_collections", "id, namespace, collection, fields_json, updated_at", 7, "core/crew", "members", "[]", updatedAt), "CREATE TABLE doc_7 (id TEXT, body TEXT)", row("doc_7", "id, body", nil, `{"letter_path":"/a"}`)),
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
		upgrading(v, "labels", slices.Concat(rows, []string{session("shell", "attn", "/p/attn", "shell"), session([]byte("blob id"), "x", "/p/x", "codex")})...),
		upgrading(v, "no sessions"),
		upgrading(v, "a session without an id", session("a", "x", "/x", "codex"), session(nil, "y", "/y", "codex")),
		upgrading(v, "a column already there", "ALTER TABLE sessions ADD COLUMN harness_title TEXT", session("a", "x", "/x", "codex")),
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
	found := []scenario{upgrading(v, "costs that convert", slices.Concat(rows, []string{session("none", ""), session("blob", []byte(`{"cursor":"b","initialized":true}`))})...)}
	for i, cost := range []any{
		`{`, `[]`, `"text"`, `7`, 7, 1.5, `{} x`, `{"initialized":1}`, `{"cursor":5}`, `{"sources":[]}`, `{"sources":{"a":5}}`,
		`{"sources":{"a":{"cursor":false}}}`, `{"ledger":{"m":{"input_tokens":1.5}}}`, `{"ledger":{"m":{"input_tokens":1e3}}}`,
		`{"ledger":{"m":{"input_tokens":9223372036854775808}}}`, `{"ledger":{"m":{"input_tokens":"1"}}}`, `{"ledger":[1]}`, `{"ledger":{"m":true}}`,
		`{"observations":{"o":{"model":1}}}`, `{"observations":{"o":{"usage":[]}}}`, `{"finalized":{}}`, `{"finalized":["a",1]}`,
		`{"ledger":{"m":{"reported_cost_usd":1e999}}}`, `{"cursor":"a\qb"}`, "{\"cursor\":\"a\tb\"}", `{"initialized":tru}`, `{"initialized":-}`,
		`{"cursor":5,"initialized":"x"}`, strings.Repeat("[", 10001),
	} {
		found = append(found, upgrading(v, fmt.Sprintf("refused cost %d", i), session("good", `{"cursor":"c"}`), session("bad", cost)))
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
		upgrading(v, "indexed notes", slices.Concat(notes, []string{textIndex(5, "body")}, rows)...),
		upgrading(v, "notes without an index", slices.Concat(notes, documents(5, "a", `{"kind":"note","body":"`+said+`"}`))...),
		upgrading(v, "no notes"),
		upgrading(v, "a damaged note", slices.Concat(notes, documents(5, "a", `{`))...),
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
	review := []string{"INSERT OR REPLACE INTO profile_migration (id, schema_version, phase) VALUES (1, 1, 'launch_required')"}
	members := declared(7, "core/crew", "members", "[]", "[]")
	bindings := documents(7,
		"alice", `{"binding_session":"open"}`, "bob", `{"binding_session":"closed"}`, "chief", `{"binding_session":"missing"}`,
		"attn", `{"binding_session":""}`, "user", `{"binding_session":null}`, "you", `{}`, "1st", `{"binding_session":17}`, "nobody", `{"binding_session":"other"}`,
	)
	sessions := []string{session("open", ""), session("closed", createdAt), session("17", ""), session("other", "")}
	return []scenario{
		upgrading(v, "names and bindings", slices.Concat(review, keys, members, bindings, sessions)...),
		upgrading(v, "no members collection", slices.Concat(keys, sessions)...),
		upgrading(v, "no members"),
		upgrading(v, "a member without a key", member("a", "p"), member(nil, "p")),
		upgrading(v, "a damaged binding", slices.Concat(keys, members, documents(7, "a", `{`))...),
		upgrading(v, "an index already there", member("a-b", "p"), "CREATE INDEX idx_sessions_member_key ON sessions(id)"),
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
	parties := []string{
		member("alice", "p1", "Alicia"), member("bob", "p1", " BOB the B "), member("carol", "p2", ""), member("Bad Key", "p1", "bad"), member("dan", "p1", "Δan"),
		session("s1", "p1", "alice"), session("s2", "p2", ""), session("s3", "p1", "Not A Key"),
		run("r1", "auto"), run("r2", "auto-planted"), run("r3", ""),
	}
	handovers := []string{
		operation("h1", "p1", "s1", "alicia", ""), operation("h2", "", "s1", "Bob the b", ""), operation("h3", "p1", "s1", "ghost", "s1"),
		operation("h4", "p1", "", "", " s1 "), operation("h5", "", "s9", "carol", "s9"), operation("h6", "p2", "", " ", " "), operation("h7", "p1", "", "", ""),
		operation("h8", "p1", "", "attn", ""),
	}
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
		upgrading(v, "everything", slices.Concat(parties, handovers, seeds, seedRows, notes, noteRows, dispatches, dispatchRows)...),
		upgrading(v, "no garden", slices.Concat(parties, handovers)...),
		upgrading(v, "notes and dispatches without seeds", slices.Concat(parties, notes, noteRows, dispatches, dispatchRows)...),
		upgrading(v, "a claim without notes", slices.Concat(parties, seeds, seed("claimed", `"tender_member":"ghost"`), seed("later", `"tender_member":"ghost"`))...),
		upgrading(v, "a member without a key", slices.Concat(parties, []string{row("crew_members", "member_key, profile_id, name", nil, "p1", "n")})...),
		upgrading(v, "a session without an id", row("sessions", "id, user_label, directory", nil, "l", "/d")),
		upgrading(v, "an operation without an id", row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, handover_tender_member",
			nil, "o", "{}", "done", "done", "s", createdAt, updatedAt, "m")),
	}
	for i, body := range []any{
		`{`, `[1]`, `"s"`, `5`, `true`, `{"a":1e999}`, `{"a":[{"b":-1e999}]}`, "", `{"a":01}`, `{"a":1,}`, []byte{0xff}, strings.Repeat(`{"a":`, 10001),
	} {
		found = append(found, upgrading(v, fmt.Sprintf("refused note %d", i), slices.Concat(parties, notes, documents(2, "good", `{}`, "zbad", body))...))
	}
	return found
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
		revisions = append(revisions, revision(i+1, literal(`{"roles":[`+role+`,null,{"name":"kept"}],"other":{"b":1, "a":"<"}}`)))
	}
	for i, config := range []string{`{}`, `null`, `{"roles":null}`, `{"roles":[]}`, `{ "roles" : [ {} ] , "b":1}`, `{"Roles":[{"stopping_point":"p"}]}`,
		`{"roles":[{"stopping_point":"p"}],"roles":[{"name":"last"}]}`, `{"roles":[null,null]}`} {
		revisions = append(revisions, revision(100+i, literal(config)))
	}
	found := []scenario{upgrading(roleStoppingPoints, "roles", revisions...), upgrading(roleStoppingPoints, "no revisions")}
	refused := []any{`{`, `[]`, "", `{"roles":{}}`, `{"roles":5}`, `{"roles":[5]}`, `{"roles":[[]]}`, []byte{0xff}}
	for _, role := range refusedFolds {
		refused = append(refused, `{"roles":[`+role+`]}`)
	}
	for i, config := range refused {
		found = append(found, upgrading(roleStoppingPoints, fmt.Sprintf("refused config %d", i), revision(1, literal(`{}`)), revision(2, literal(config))))
	}

	var operations []string
	for i, resolved := range foldable {
		operations = append(operations, operation(fmt.Sprintf("o%02d", i), "{}", literal(resolved)))
	}
	v := pendingStopping
	operations = append(operations, operation("kept", "{}", literal(`{ "b":1, "a":2 }`)), operation("null", "{}", literal(`null`)), operation("none", "{}", literal("")))
	latest := []string{revision(3, literal(`{"roles":[]}`)), revision(9, literal(`{"latest": "<kept as it is>"}`))}
	found = append(found,
		upgrading(v, "operations and preferences", slices.Concat(operations, latest)...),
		upgrading(v, "no preferences", operations...),
		upgrading(v, "a blob of preferences", revision(1, literal([]byte{0xff, 0x00}))),
		upgrading(v, "the last revision number", revision(9223372036854775807, literal(`{}`))),
		upgrading(v, "preferences without a number", "ALTER TABLE delegation_preference_revisions RENAME TO kept", "CREATE TABLE delegation_preference_revisions (revision INTEGER, parent INTEGER, restores INTEGER, config TEXT, origin TEXT, message TEXT, created_at TEXT)", row("delegation_preference_revisions", "revision, config", "x", "{}")),
		upgrading(v, "an operation without an id", operation(nil, "{}", literal(`{}`))),
	)
	for i, resolved := range refusedFolds {
		found = append(found, upgrading(v, fmt.Sprintf("refused operation %d", i), operation("a", "{}", literal(`{"stopping_point":"p"}`)), operation("b", "{}", literal(resolved))))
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
	found := []scenario{upgrading(v, "observations", slices.Concat(rows, []string{cost("none", ""), cost("other", "not json"), cost("blob", []byte(`{"sources":{"a":{"finalized":["codex:b"]}}}`))})...)}
	found = append(found, upgrading(v, "a session without an id", cost(nil, `{"x":"codex:"}`)))
	for i, state := range []any{
		`codex:`, `["codex:"]`, `{"sources":["codex:"]}`, `{"sources":{"codex:":5}}`, `{"sources":{"a":{"observations":["codex:"]}}}`,
		`{"sources":{"a":{"finalized":"codex:"}}}`, `{"sources":{"a":{"finalized":[1,"codex:"]}}}`, `{"x":"codex:",}`, `{"sources":{"":5},"x":"codex:"}`,
	} {
		found = append(found, upgrading(v, fmt.Sprintf("refused cost %d", i), cost("good", `{"sources":{"a":{"finalized":["codex:x"]}}}`), cost("zbad", state)))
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
			upgrading(v, "indexed seeds", slices.Concat(seeds, rows, []string{textIndex(1, "body")}, entries)...),
			upgrading(v, "seeds without an index", slices.Concat(seeds, rows)...),
			upgrading(v, "no seeds"),
		)
	}
	return append(found,
		upgrading(pausedSeedsParked, "a damaged seed", slices.Concat(seeds, documents(1, "a", `{`))...),
		upgrading(parkedSeedsIndexed, "a damaged entry", slices.Concat(seeds, []string{textIndex(1, "body"), indexed(1, "a", "w", `{`)})...),
	)
}

func seedMoveScenarios() []scenario {
	v := seedRemindersMoved
	seeds := declared(1, "core/garden", "seeds", "[]", "[]")
	found := []scenario{
		upgrading(v, "reminders", slices.Concat(seeds, documents(1,
			"a", `{"reminder":"look","remind_at":1700000000,"x":1.50}`, "b", `{"reminder":7,"remind_at":"12"}`, "c", `{"reminder":{"a":1},"remind_at":1.5}`,
			"d", `{"reminder":null,"remind_at":1}`, "e", `{"remind_at":1}`, "f", `{}`, "g", `{"reminder":"r","remind_at":"soon"}`,
		))...),
		upgrading(v, "no seeds"),
		upgrading(v, "a reminder without a time", slices.Concat(seeds, documents(1, "a", `{"reminder":"r"}`))...),
		upgrading(v, "a damaged seed", slices.Concat(seeds, documents(1, "a", `{`))...),
		upgrading(v, "reminders already there", "CREATE TABLE seed_reminders (x)"),
	}

	v = seedBodiesMoved
	fields := `[{"name":"status","type":"string"},{"name":"rank","type":"number"},{"name":"done","type":"bool"},{"name":"absent","type":"string"}]`
	indexedSeeds := slices.Concat(declared(1, "core/garden", "seeds", fields, `["title","body"]`), []string{textIndex(1, "title", "body")})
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
		upgrading(v, "bodies", slices.Concat(indexedSeeds, seed, moved)...),
		upgrading(v, "bodies of seeds without text", slices.Concat(bare, seed, moved)...),
		upgrading(v, "no seeds collection"),
		upgrading(v, "no seeds in the collection", indexedSeeds...),
		upgrading(v, "a declaration without fields", declared(1, "core/garden", "seeds", "", "[]")...),
		upgrading(v, "damaged fields", slices.Concat(declared(1, "core/garden", "seeds", "[{", "[]"), seed)...),
		upgrading(v, "damaged text", slices.Concat(declared(1, "core/garden", "seeds", "[]", "{"), seed)...),
		upgrading(v, "bodies already there", slices.Concat(indexedSeeds, declared(9, "core/garden", "seed_bodies", "null", "[]"))...),
		upgrading(v, "a seed that is a blob", slices.Concat(indexedSeeds, documents(1, "a", []byte(`{"title":"t","body":"b"}`)))...),
		upgrading(v, "text without an index", slices.Concat(declared(1, "core/garden", "seeds", "[]", `["title"]`), seed)...),
	)
	for i, body := range []string{`{`, `[]`, `"s"`, `7`, `{"body":5}`, `{"body":["x"]}`, `{"BODY":{}}`, `{"title":5}`, `{"title":["t"],"body":"b"}`, `{"body":1,"body":"x"}`} {
		found = append(found, upgrading(v, fmt.Sprintf("refused seed %d", i), slices.Concat(bare, seed, documents(1, "zbad", body))...))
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
	chief := []string{row("profiles", "id, name, created_at, chief_member", "p", "n", createdAt, "chief"), row("profiles", "id, name, created_at", "q", "m", createdAt)}
	setting := func(key string, value any) []string { return []string{row("settings", "key, value", key, value)} }
	copied := func(key, value string) []string {
		return []string{row("settings", "key, value, copied_from", key, value, "elsewhere")}
	}
	found := []scenario{
		upgrading(v, "members", slices.Concat(members, agents, chief)...),
		upgrading(v, "a damaged member", slices.Concat(members, documents(7, "a", `{`))...),
		upgrading(v, "damaged fields", declared(7, "core/crew", "members", "{", "[]")...),
	}
	for _, next := range []struct {
		version int
		key     string
	}{{harnessNamed, "garden.advisor"}, {newSessionAgentNamed, "new_session_agent"}} {
		other := declared(2, "a", "b", "[]", "[]")
		found = append(found,
			upgrading(next.version, "a used home", other...),
			upgrading(next.version, "an unused home"),
			upgrading(next.version, "a blank setting", slices.Concat(other, setting(next.key, "  "))...),
			upgrading(next.version, "a null setting", slices.Concat(other, setting(next.key, nil))...),
			upgrading(next.version, "a chosen setting", slices.Concat(other, setting(next.key, "mine"))...),
			upgrading(next.version, "a copied setting", slices.Concat(other, copied(next.key, ""))...),
		)
	}

	v = codexTerminals
	session := func(id string, profile any) string {
		return row("sessions", "id, user_label, directory, profile_id", id, "l", "/d", profile)
	}
	return append(found,
		upgrading(v, "profiles", session("a", "p1"), session("b", "p1"), session("c", "p2"), session("d", ""), session("e", "é\xff"), session("f", []byte("p3")), session("g", 7), row("adapter_terminals", "terminal_id, owner", "codex-server-f64551fc", "someone")),
		upgrading(v, "no profiles"),
	)
}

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

const modelNames = 1795434433082663

func setting(keySQL, valueSQL, copiedFrom string) string {
	return fmt.Sprintf("INSERT OR REPLACE INTO settings (key, value, copied_from) VALUES (%s, %s, %s)", keySQL, valueSQL, literal(copiedFrom))
}

func modelNameScenarios() []scenario {
	rich := `{"roles":[{"name":"a","choices":[{"selection":{"harness":"h","provider":"openai","model":"gpt"}},{"selection":{"provider":"p","model":"p/m"}},{"selection":{"provider":"","model":"m"}},{"selection":{"provider":5,"model":"m"}},{"selection":{"provider":"x","extra":true}},{"selection":"text"},{"selection":{"Provider":"case","model":"kept"}},null,7]},{"choices":"no"},"text"],"fallback":{"selection":{"provider":"a<b>&","model":"é \u2028 \u0001 \t \b \f \n \r \u007f \uffff \/ \" \\"}},"numbers":[1e21,1e20,-0,100.0,12345678901234567890,1.5e-7,0.000001,1E+2,-1e-400,1e-400,0.1,-12.5e3],"dup":1,"dup":{"b":1,"a":2},"é":1,"z":1,"A":1}`
	found := []scenario{
		upgrading(modelNames, "rows that are rewritten",
			revision(1, literal(rich)),
			revision(2, "'null'"), revision(3, "'[]'"), revision(4, "'5'"), revision(5, `'"s"'`), revision(6, "' {} '"),
			revision(7, `'{"fallback":null,"roles":[{"choices":[{"selection":{"provider":"p","model":"m"}}]}],"roles":[]}'`),
			revision(8, bytesText("{\"fallback\":{\"selection\":{\"provider\":\"\xff\xfe\",\"model\":\"m\xc3\"}}}")),
			revision(9, literal(`{"fallback":{"selection":{"provider":"\ud800","model":"\ud83d\ude00\udc00"}}}`)),
			revision(10, `CAST('{"fallback":{"selection":{"provider":"b","model":"lob"}}}' AS BLOB)`),
			revision(11, literal(strings.Repeat("[", 9000)+strings.Repeat("]", 9000))),
			operation("r1", "{}", `'{"selection":{"provider":"p","model":"m"},"other":[1.50]}'`),
			operation("r2", "{}", "''"),
			operation("r3", "{}", `'{"selection":[]}'`),
			operation("r4", "{}", "'7'"),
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
		found = append(found, upgrading(modelNames, fmt.Sprintf("bad config %d", i), revision(1, bytesText(bad))))
	}
	return append(found,
		upgrading(modelNames, "bad preferences", revision(1, "'{}'"), operation("r1", "{}", `'{"selection"'`)),
		upgrading(modelNames, "operation without an id", operation(nil, "{}", "'{}'")),
		upgrading(modelNames, "bad tier overrides", setting("'model_tier_overrides'", "'[1,'", "")),
		upgrading(modelNames, "nothing to rewrite"),
	)
}

const (
	dispatchMachine = 1795466678307445
	seedAutomation  = 1795485089532374
)

func hostedSession(id, hostSQL, copiedFrom, profile, directory string) string {
	columns, values := "", ""
	if copiedFrom != "" {
		columns, values = ", copied_from", ", "+literal(copiedFrom)
	}
	return fmt.Sprintf("INSERT INTO sessions (id, user_label, directory, host, profile_id%s) VALUES (%s, 'label', %s, %s, %s%s)", columns, literal(id), literal(directory), hostSQL, literal(profile), values)
}

func automationRun(id string, definition int, seed, created string) string {
	return fmt.Sprintf("INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, seed_id) VALUES (%s, %d, %s, 1, '{}', 'done', 't', 's', %s, %s, %s)", literal(id), definition, literal("o-"+id), literal(created), literal(created), literal(seed))
}

func binding(id string, definition int, seed, created string) string {
	return fmt.Sprintf("INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, status, created_at, updated_at, seed_id) VALUES (%s, %d, %s, 't', 's', 'released', %s, %s, %s)", literal(id), definition, literal("k-"+id), literal(created), literal(created), literal(seed))
}

func gardenBackfillScenarios() []scenario {
	fields := `[{"name":"a","type":"string","unknown":1e999},null,{}]`
	found := []scenario{
		upgrading(dispatchMachine, "dispatches", slices.Concat(declared(7, "core/garden", "dispatches", fields, ""), []string{
			hostedSession("s1", "'box'", "", "", "/d"),
			hostedSession("s2", "'box'", "home-1", "", "/d"),
			hostedSession("s3", "''", "", "", "/d"),
			hostedSession("s4", "'box'", "", "", "/d"),
			hostedSession("s6", "'box'", "", "", "/d"),
			document(7, "s1", "'{}'"), document(7, "s2", `'{"x":1}'`), document(7, "s3", `'{"machine":null}'`),
			document(7, "s4", `'{"machine":"kept"}'`), document(7, "s5", "'{}'"), document(7, "s6", "'[1]'"),
		})...),
		upgrading(dispatchMachine, "no dispatches collection", hostedSession("s1", "'box'", "", "", "/d")),
		upgrading(dispatchMachine, "malformed dispatch", slices.Concat(declared(7, "core/garden", "dispatches", "[]", ""), []string{hostedSession("s1", "'box'", "", "", "/d"), document(7, "s1", "'{'")})...),
		upgrading(dispatchMachine, "dispatches without their table", declared(7, "core/garden", "dispatches", "null", "")[0]),
		upgrading(seedAutomation, "seeds", slices.Concat(declared(3, "core/garden", "seeds", fields, ""), []string{
			document(3, "both", "'{}'"), document(3, "zero", `'{"automation_id":0}'`), document(3, "set", `'{"automation_id":9}'`),
			document(3, "bound", `'{"automation_id":null}'`), document(3, "none", "'{}'"), document(3, "", "'{}'"), document(3, "text", `'{"automation_id":"0"}'`),
			automationRun("r1", 1, "both", "2020-01-01"), automationRun("r2", 2, "both", "2020-01-02"), automationRun("r3", 3, "both", "2020-01-02"),
			automationRun("r4", 4, "zero", "2020-01-01"), automationRun("r5", 5, "set", "2020-01-01"), automationRun("r6", 6, "", "2020-01-01"),
			automationRun("r7", 8, "text", "2020-01-01"),
			binding("b1", 7, "bound", "2020-01-01"), binding("b2", 8, "both", "2021-01-01"),
		})...),
		upgrading(seedAutomation, "no seeds collection"),
	}
	for i, bad := range []string{
		"{", "", "{}", "1", `"x"`, "true", "[1]", `["x"]`, "[[]]", "[{},true]", `[{"name":5}]`, `[{"TYPE":[]}]`,
		`[{},{"Name":{}}]`, `[{"type":false,"name":1}]`,
	} {
		found = append(found, upgrading(dispatchMachine, fmt.Sprintf("bad fields %d", i), declared(7, "core/garden", "dispatches", bad, "")...))
	}
	return append(found,
		upgrading(seedAutomation, "bad seed fields", declared(3, "core/garden", "seeds", "{", "")...),
		upgrading(dispatchMachine, "fields named in any case", declared(7, "core/garden", "dispatches", `[{"NAME":"a","Type":"b","ſ":1}]`, "")...),
	)
}

const machineIDs = 1795743017234424

func desktop(id, profile, orderKey, treeSQL, activeSQL, focusSQL string) string {
	return fmt.Sprintf("INSERT INTO desktops (id, profile_id, order_key, tree_json, active_pane_id, focus_history, created_at, updated_at) VALUES (%s, %s, %s, %s, %s, %s, '%s', '%s')", id, literal(profile), literal(orderKey), treeSQL, activeSQL, focusSQL, stored, stored)
}

func machineScenarios() []scenario {
	hashed := markdownTile("/notes/a.md")
	hashedB := markdownTile("/notes/b <&>.md")
	rich := []string{
		"INSERT INTO outposts (id, name, destination, host_key, daemon_id, added_at, paired_at, home) VALUES ('op1', 'Box', 'me@box', 'key', 'daemon', '2020-01-01', '2020-01-02', '/home/me')",
		"INSERT INTO outposts (id, name, destination, added_at) VALUES ('op2', 'Other', 'me@other', '2020-01-01')",
		hostedSession("own", "''", "", "", "/d"), hostedSession("far", "'op1'", "", "", "/d"), hostedSession("copied", "'elsewhere'", "home-1", "", "/d"),
		"INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t1', 'far')",
		"INSERT INTO recent_locations (host, path, last_seen) VALUES ('', '/a', '2020-01-01'), ('op1', '/b', '2020-01-01')",
		"INSERT INTO file_activity (path, source, last_at, host) VALUES ('/a', 'open', '2020-01-01', ''), ('/b', 'open', '2020-01-01', 'op1')",
		"INSERT INTO markdown_annotation_drafts (path, annotations_json, generation, updated_at, host) VALUES ('/a', '[]', 1, '2020-01-01', '')",
		"INSERT INTO code_nav_setups (host, repository, language, session_id) VALUES ('', 'r', 'go', 'own')",
		operation("r1", `{"resolved_host":""}`, "''"), operation("r2", `{"resolved_host":"op1"}`, "''"),
		operation("r3", "{}", "''"), operation("r4", "not json", "''"),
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
	garden := slices.Concat(
		declared(7, "core/garden", "dispatches", "[]", ""), declared(8, "core/garden", "beds", "[]", ""),
		[]string{
			document(7, "d1", `'{"machine":""}'`), document(7, "d2", `'{"machine":"op1"}'`), document(7, "d3", "'{}'"),
			document(8, "b1", `'{"repo_paths":[{"machine":"","path":"a"},{"machine":"op1","path":"b"},{"path":"c"}]}'`),
			document(8, "b2", `'{"repo_paths":[]}'`), document(8, "b3", "'{}'"), document(8, "b4", `'{"repo_paths":[{"machine":"","n":1.50}]}'`),
		},
	)
	tile := func(id, params string) string {
		return `{"type":"tile","tile_kind":"markdown","tile_id":"` + id + `","tile_params":"` + params + `"}`
	}
	trees := []string{
		desktop("'d1'", "p", "a", literal(`{"type":"split","split_id":"s","direction":"vertical","ratio":0.5,"children":[`+tile(hashed, "/notes/a.md")+","+tile("tile-x", "  /notes/b <&>.md  ")+","+tile("tile-y", `{\"host\":\"h\"}`)+`,{"type":"pane","pane_id":"p1"},{"type":"tile","tile_kind":"browser","tile_id":"b","tile_params":"http://x"}]}`), literal(hashed), literal(`["`+hashed+`","p1","tile-x","`+hashed+`"]`)),
		desktop("'d2'", "p", "b", literal(tile(hashed, "/notes/a.md")), literal(hashed), "'not json'"),
		desktop("'d3'", "p", "c", literal(tile(hashedB, "/notes/b <&>.md")), "''", "'null'"),
		desktop("'d4'", "p", "d", literal(tile(hashed, "/notes/a.md")), "'other'", literal(`[null,"`+hashed+`"]`)),
		desktop("'d5'", "p", "e", literal(`{"type":"tile","tile_kind":"markdown","tile_id":"other","tile_params":"rel/é\u2028.md","n":[1.50E+2,12345678901234567890123,-0,1e999],"html":"<&>","dup":1,"dup":2,"children":"none","Z":1,"a":{}} trailing `), "''", "'[1]'"),
		desktop("'d6'", "p", "f", literal(`"markdown"`), "''", "'[]'"),
		desktop("'d7'", "p", "g", literal(`{"type":"split","children":[`+tile("e", "")+","+tile("s", "   ")+`,{"type":"tile","tile_kind":"markdown","tile_params":5},{"type":"Tile","tile_kind":"markdown","tile_params":"x"},{"Type":"tile","tile_kind":"markdown","tile_params":"x"},{"type":"split","children":[`+tile("deep", "/notes/c.md")+`]}]}`), "'deep'", `'["deep"]'`),
		desktop("'d8'", "p", "h", bytesText("{\"type\":\"tile\",\"tile_kind\":\"markdown\",\"tile_params\":\"/notes/\xff.md\",\"tile_id\":\"q\"}"), bytesText("\xff"), bytesText("[\"\xfe\"]")),
		desktop("'d9'", "p", "i", literal(`[`+tile(hashed, "/notes/a.md")+"]"), "''", "'[]'"),
		desktop("'d10'", "p", "j", literal(`{"children":[`+tile(hashed, "/notes/a.md")+`],"children":[`+tile(markdownTile("/notes/dup.md"), "/notes/dup.md")+`]}`), literal(markdownTile("/notes/dup.md")), "'[]'"),
	}
	found := []scenario{
		upgrading(machineIDs, "rows that name this machine", slices.Concat(rich, garden, trees)...),
		upgrading(machineIDs, "nothing of this machine"),
		upgrading(machineIDs, "a deep tree", desktop("'d'", "p", "a", literal(nested(4000, tile(hashed, "/notes/a.md"))), literal(hashed), "'[]'")),
		upgrading(machineIDs, "no garden collections but desktops", trees...),
		upgrading(machineIDs, "machines already there", "CREATE TABLE machines (x)"),
		upgrading(machineIDs, "a table is gone", "DROP TABLE code_nav_setups"),
		upgrading(machineIDs, "no delegation operations", "DROP TABLE delegation_operations"),
		upgrading(machineIDs, "bad dispatch fields", declared(7, "core/garden", "dispatches", "{", "")...),
		upgrading(machineIDs, "bad bed fields", slices.Concat(declared(7, "core/garden", "dispatches", "[]", ""), declared(8, "core/garden", "beds", "1", ""))...),
		upgrading(machineIDs, "malformed bed", slices.Concat(declared(8, "core/garden", "beds", "[]", ""), []string{document(8, "b", "'{'")})...),
		upgrading(machineIDs, "desktop without an id", desktop("NULL", "p", "a", literal(`{"x":"markdown"}`), "''", "'[]'")),
	}
	for i, bad := range []string{
		`markdown "markdown"`, `{"x":"markdown"`, `["markdown",]`, `]"markdown"`, `}"markdown"`, `{"markdown" 1}`, `{"x":"markdown",}`, `  tru"markdown"`,
		`{"markdown":01}`, `"markdown` + "\x00" + `"`,
	} {
		found = append(found, upgrading(machineIDs, fmt.Sprintf("bad tree %d", i), desktop("'d'", "p", "a", bytesText(bad), "''", "'[]'")))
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
	return fmt.Sprintf("INSERT INTO machines (id, name, transport, destination, added_at) VALUES (%s, %s, %s, %s, '%s')", literal(id), literal(name), literal(transport), literal("to-"+id), stored)
}

func profile(idSQL, deleted string) string {
	return fmt.Sprintf("INSERT INTO profiles (id, name, created_at, deleted_at) VALUES (%s, lower(hex(randomblob(8))), '%s', %s)", idSQL, stored, literal(deleted))
}

func folderScenarios() []scenario {
	found := []scenario{
		upgrading(selfName, "named after the host", machine("m1", "elsewhere", "ssh")),
		upgrading(selfName, "another machine has the name", machine("m1", strings.ToUpper(shortHost()), "reverse")),
		upgrading(selfName, "already named", "UPDATE machines SET name = 'mine'"),
		upgrading(selfName, "no row for this machine", "DELETE FROM machines"),
		upgrading(selfName, "no machines", "DROP TABLE machines"),
	}
	roots := []string{"/a/My Notes", "/x/ÄÖ İ K ẞ", "/", "", "rel", "/a/b///", ".", "..", "/a/.hidden", "/A_B-C.9", "/tab\there", "é"}
	folders := []string{folder("'bytes'", bytesText("/x/A\xff\xfeB")), folder("7", bytesText("/blob")), folder("'cut'", bytesText("/x/a\xe2\x80z"))}
	for i, root := range roots {
		folders = append(folders, folder(literal(fmt.Sprint("f", i)), literal(root)))
	}
	found = append(found,
		upgrading(copyNames, "copy names", folders...),
		upgrading(copyNames, "no folders"),
		upgrading(copyNames, "folder without an id", folder("NULL", "'/a'")),
		upgrading(copyNames, "column already there", "ALTER TABLE notebook_folders ADD COLUMN copy_name TEXT"),
		upgrading(homeDesktop, "profiles get a home",
			profile("'p1'", ""), profile("'p2'", ""), profile("'gone'", "2020-01-01"), profile(bytesText("p\xff"), ""),
			desktop("'d1'", "p1", "a", "''", "''", "'[]'"), desktop("'d2'", "p1", "i", "''", "''", "'[]'"),
			desktop("'d3'", "p2", "01", "''", "''", "'[]'"),
		),
		upgrading(homeDesktop, "nothing sorts first", desktop("'d1'", "p1", "0", "''", "''", "'[]'"), profile("'p1'", "")),
		upgrading(homeDesktop, "nothing sorts before two zeros", desktop("'d1'", "p1", "00", "''", "''", "'[]'"), profile("'p1'", "")),
		upgrading(homeDesktop, "profile without an id", profile("NULL", "")),
		upgrading(homeDesktop, "home id taken", profile("'p1'", ""), desktop("'p1/home'", "other", "a", "''", "''", "'[]'")),
		upgrading(homeDesktop, "kind already there", "ALTER TABLE desktops ADD COLUMN kind TEXT"),
	)
	return found
}

const seedWaits = 1795955813372625

func standby(seed, tender string) string {
	return fmt.Sprintf("INSERT INTO seed_standby (seed_id, profile_id, tender, note, set_at, set_by) VALUES (%s, 'p', %s, 'note é', '2020-01-01T00:00:00Z', 'me')", literal(seed), literal(tender))
}

func reminder(seedSQL, atSQL, storedSQL string) string {
	return fmt.Sprintf("INSERT INTO seed_reminders (seed_id, remind_at, reminder) VALUES (%s, %s, %s)", seedSQL, atSQL, storedSQL)
}

func alone(seed, tender, written string) []string {
	return []string{document(3, seed, literal(`{"profile_id":"p1","tender":"`+tender+`"}`)), reminder(literal(seed), "1600000000", bytesText(written))}
}

func waitScenarios() []scenario {
	rows := slices.Concat(declared(3, "core/garden", "seeds", "broken fields are not read", ""), []string{
		standby("both", "t1"), standby("lonely", "t2"), standby("untended", ""),
		reminder("'both'", "1500000000", "'not read'"),
		"INSERT INTO profile_settings (profile_id, key, value) SELECT id, 'garden.tender_resume', ' AnY ' FROM profiles",
		profile("'p1'", ""), profile("'p2'", ""),
		"INSERT INTO profile_settings (profile_id, key, value) VALUES ('p1', 'garden.tender_resume', 'watches'), ('p2', 'garden.tender_resume', 'off'), ('p1', 'other', 'any')",
		document(3, "numbers", `'{"profile_id":5,"tender":1.5}'`), reminder("'numbers'", "7.0", "'{}'"),
		document(3, "nothing", "'{}'"), reminder("'nothing'", "1600000000", "'{}'"),
		reminder("'no seed'", "1600000000", "'not read'"),
		document(3, "textual", `'{"tender":"t"}'`), reminder("'textual'", "' 12'", "'null'"),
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
		upgrading(seedWaits, "waits", append(rows, alone("untended alone", "", "{}")...)...),
		upgrading(seedWaits, "no seeds collection", standby("lonely", "t"), reminder("'alone'", "1", "'not read'")),
		upgrading(seedWaits, "nothing to move"),
		upgrading(seedWaits, "malformed seed ends the reading", slices.Concat(declared(3, "core/garden", "seeds", "[]", ""), alone("a", "t", "{}"), []string{document(3, "b", "'{'"), reminder("'b'", "1", "'{}'")}, alone("c", "t", "{}"))...),
		upgrading(seedWaits, "deadline that is no number", slices.Concat(declared(3, "core/garden", "seeds", "[]", ""), []string{document(3, "a", "'{}'"), reminder("'a'", "'soon'", "'{}'")})...),
		upgrading(seedWaits, "deadline that is a fraction", slices.Concat(declared(3, "core/garden", "seeds", "[]", ""), []string{document(3, "a", "'{}'"), reminder("'a'", "1.5", "'{}'")})...),
		upgrading(seedWaits, "reminder without a seed id", slices.Concat(declared(3, "core/garden", "seeds", "[]", ""), []string{document(3, "", "'{}'"), "INSERT INTO seed_reminders (seed_id, remind_at, reminder) VALUES (NULL, 1, '{}')"})...),
		upgrading(seedWaits, "waits already there", "CREATE TABLE seed_waits (x)"),
		upgrading(seedWaits, "no standby", "DROP TABLE seed_standby"),
		upgrading(seedWaits, "no profile settings", "DROP TABLE profile_settings"),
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
		found = append(found, upgrading(seedWaits, fmt.Sprintf("bad reminder %d", i), slices.Concat(declared(3, "core/garden", "seeds", "[]", ""), alone("a", "t", written))...))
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
		upgrading(joinQueue, "specs that join", rows...),
		upgrading(joinQueue, "no specs"),
		upgrading(joinQueue, "a spec SQLite cannot read ends the reading", definition(1, "'{}'"), definition(2, "'not json'"), definition(3, "'{}'")),
		upgrading(joinQueue, "a spec SQLite cannot read stands first", definition(1, "'{'"), definition(2, "'{}'")),
		upgrading(joinQueue, "spec that is null", "ALTER TABLE automation_definitions RENAME TO old", "CREATE TABLE automation_definitions (id INTEGER PRIMARY KEY, spec_json TEXT)", "INSERT INTO automation_definitions VALUES (1, NULL)"),
		upgrading(joinQueue, "id that is text", "ALTER TABLE automation_definitions RENAME TO old", "CREATE TABLE automation_definitions (id TEXT, spec_json TEXT)", "INSERT INTO automation_definitions VALUES ('a', '{}')"),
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
		found = append(found, upgrading(joinQueue, fmt.Sprintf("odd spec %d", i), definition(7, bytesText(spec))))
	}
	return found
}

const fileRename = 1796682782768354

func renameScenarios() []scenario {
	collections := slices.Concat(declared(1, "core/garden", "notes", "[]", ""), declared(2, "core/garden", "seeds", "[]", ""))
	evidence := `{"check_results":{"a":{"report":{"evidence":[{"artifact":"x.md","n":1.50},{"file":"y"},{"artifact":null,"file":"old"},"s",null]}},"b":{"report":{"evidence":"no"}},"c":"no","d":{"report":{"evidence":[{"artifact":{"artifact":1}}]}}},"artifact":"kept","html":"<&>\u2028","big":12345678901234567890}`
	rows := slices.Concat(collections, []string{
		"INSERT INTO bus_events (name, created_at) VALUES ('garden.seed.artifact.changed', '2020-01-01'), ('other', '2020-01-01')",
		"INSERT INTO garden_seed_event_sources (source_kind, source_id, event_name, event_seq) VALUES ('s', '1', 'garden.seed.artifact.changed', 1)",
		document(1, "a", `'{"artifact":"a.md","document":"old","z":[1e21,-0]}'`), document(1, "b", `'{"artifact":null}'`),
		document(1, "c", `'{"other":"artifact","nested":{"artifact":1}}'`), document(1, "d", "'null'"), document(1, "e", `'{"Artifact":"case"}'`),
		document(1, "f", `'{"artifact":1,"artifact":2}'`), document(1, "g", bytesText("{\"artifact\":\"\xff\"}")),
		document(1, "h", `CAST('{"artifact":"blob"}' AS BLOB)`),
		document(2, "seed", literal(evidence)),
		document(2, "none", `'{"check_results":[{"report":{"evidence":[{"artifact":1}]}}],"x":"artifact"}'`),
		document(2, "shadowed", `'{"check_results":{"a":{"report":{"evidence":[{"artifact":1}]}},"a":{}}}'`),
	})
	found := []scenario{
		upgrading(fileRename, "names and documents", rows...),
		upgrading(fileRename, "no collections"),
		upgrading(fileRename, "source already renamed", "INSERT INTO garden_seed_event_sources (source_kind, source_id, event_name, event_seq) VALUES ('s', '1', 'garden.seed.artifact.changed', 1), ('s', '1', 'garden.seed.file.changed', 2)"),
		upgrading(fileRename, "bad note fields", declared(1, "core/garden", "notes", "{", "")...),
		upgrading(fileRename, "no table of notes", declared(1, "core/garden", "notes", "[]", "")[0]),
	}
	for i, body := range []string{
		`{"artifact"`, `["artifact"]`, `"artifact"`, `{"artifact":1,"x":1e400}`, `{"artifact":{"a/b":[0,-1e400]}}`, `x "artifact"`, `5 "artifact"`,
	} {
		found = append(found, upgrading(fileRename, fmt.Sprintf("bad note %d", i), slices.Concat(declared(1, "core/garden", "notes", "[]", ""), []string{document(1, "n", literal(body))})...))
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
		name: fmt.Sprintf("%d %s", version, name), mode: fmt.Sprintf("to:%d", version), env: env,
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
		profile(literal(id), ""),
		fmt.Sprintf("INSERT INTO profile_settings (profile_id, key, value) VALUES (%s, 'notebook.root', %s)", literal(id), literal(root)),
	}
}

func activity(pathSQL, source, sessionSQL, hostSQL string) string {
	return fmt.Sprintf("INSERT INTO file_activity (path, source, session_id, last_at, count, host, use_score) VALUES (%s, %s, %s, '%s', 2, %s, 1.5)", pathSQL, literal(source), sessionSQL, stored, hostSQL)
}

func activities(paths ...string) []string {
	var rows []string
	for _, path := range paths {
		rows = append(rows, activity(literal(path), "open", "NULL", thisMachine))
	}
	return rows
}

func activityScenarios() []scenario {
	userHome, _ := os.UserHomeDir()
	everyRoot := func(at string) []string {
		return slices.Concat(
			rooted("vault", at+"/vault"), rooted("linked", at+"/link"), rooted("inner", at+"/vault/inner"), rooted("other", "  "+at+"/other/ \n"),
			rooted("tilde", "~/attn-compare-nowhere"), rooted("relative", "relative/dir"), rooted("loop", at+"/loop"),
			rooted("missing", at+"/missing/deeper"), rooted("vaultb", at+"/vault-b/./x/.."), rooted("dangling", at+"/dangling"), rooted("dot", "."),
			[]string{
				hostedSession("with-profile", thisMachine, "", "other", "/d"), hostedSession("without", thisMachine, "", "", "/d"),
				activity("'/by/session'", "open", "'with-profile'", thisMachine), activity(literal(at+"/vault/n.md"), "edit", "'without'", thisMachine),
				activity(literal(at+"/vault/m.md"), "open", "'gone'", "'another-machine'"),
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
			return slices.Concat(rooted("homely", "~"), rooted("inside", "~/attn-notebook/sub"), activities(userHome+"/x.md", userHome+"/attn-notebook/sub/y.md", userHome+"/attn-notebook/z.md", at+"/z"))
		}),
		notebooks(activityProfiles, "one profile takes the rest", unset, func(at string) []string {
			return activities(at+"/vault/a.md", "/outside")
		}),
		notebooks(activityProfiles, "no row for this machine", unset, func(at string) []string {
			return slices.Concat(activities(at+"/vault/a.md"), rooted("vault", at+"/vault"), []string{"DELETE FROM machines"})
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

func copiedSession(id, host string) string {
	return hostedSession(id, literal(host), "home-1", "", "/d")
}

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
		upgrading(selfFromCopies, "takes the id of its copies", alignRows()...),
		upgrading(selfFromCopies, "outpost stays", append(alignRows(), machine("m1", "n", "ssh"))...),
		upgrading(selfFromCopies, "sessions of its own", append(alignRows(), hostedSession("own", thisMachine, "", "", "/d"))...),
		upgrading(selfFromCopies, "copies of two hosts", append(alignRows(), copiedSession("c3", "third"))...),
		upgrading(selfFromCopies, "copies of itself", hostedSession("c1", thisMachine, "home-1", "", "/d")),
		upgrading(selfFromCopies, "no copies"),
		upgrading(selfFromCopies, "no row for this machine", "DELETE FROM machines"),
		upgrading(selfFromCopies, "no table of views", append(alignRows(), "DROP TABLE views")...),
		upgrading(selfFromCopies, "no table of asks", copiedSession("c1", "their-id"), "DROP TABLE asks"),
		upgrading(selfFromCopies, "host that is not UTF-8", hostedSession("c1", bytesText("h\xff"), "home-1", "", "/d")),
	}
}

func location(hostSQL, path, repo string) string {
	return fmt.Sprintf("INSERT INTO recent_locations (host, path, last_seen, use_count, repo_root) VALUES (%s, %s, '%s', 3, %s)", hostSQL, literal(path), stored, repo)
}

func locationScenarios() []scenario {
	rows := []string{
		location(thisMachine, "/work/a", "NULL"), location(thisMachine, "/work/b", "'/repo'"), location("'box'", "/work/a", "''"),
		location(thisMachine, "/nobody", "NULL"), location("'box'", "/repo-only", "'/repo'"),
		hostedSession("s1", thisMachine, "", "p1", "/work/a"), hostedSession("s2", thisMachine, "", "p2", "/work/a"), hostedSession("s3", thisMachine, "", "p1", "/repo"),
		hostedSession("s4", "'box'", "", "p3", "/work/a"), hostedSession("s5", thisMachine, "", "", "/nobody"),
		"DROP TRIGGER machine_required_sessions_insert",
		hostedSession("s6", "''", "", "p4", "/work/b"),
	}
	return []scenario{
		upgrading(locationProfiles, "places of profiles", append(rows, profile("'p1'", ""), profile("'p2'", ""))...),
		upgrading(locationProfiles, "one live profile", append(rows, profile("'gone'", "2020-01-01"))...),
		upgrading(locationProfiles, "no row for this machine", append(rows, "DELETE FROM machines", "DROP TRIGGER machine_required_recent_locations_insert", location("''", "/work/a", "NULL"))...),
		upgrading(locationProfiles, "no machines", "DROP TABLE machines"),
		upgrading(locationProfiles, "a column the new table lacks", "ALTER TABLE recent_locations ADD COLUMN extra TEXT"),
		upgrading(locationProfiles, "nothing seen"),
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
		hostedSession("own", thisMachine, "", "", "/d"), hostedSession("copy", "'m1'", "home-1", "", "/d"),
		"INSERT INTO session_runtime (session_id, state, home_id) VALUES ('own', 'idle', ''), ('copy', 'idle', ''), ('homed', 'idle', 'home-1'), ('orphan', 'x', '')",
		"INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t1', 'own'), ('t2', 'copy'), ('t3', 'gone')",
		"INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at, copied_from) VALUES ('r1', 'p', 't', 'x', 'always', 'm', 'a', ''), ('r2', 'p', 't', 'x', 'session', 'm', 'a', 'home-1')",
		"INSERT INTO worktrees (path, branch, main_repo, created_at) VALUES ('/w', 'b', '/m', 'x')",
		"INSERT INTO monitored_worktree_repositories (main_repo) VALUES ('/m')",
		"INSERT INTO supervised_parks (child, parked_at) VALUES ('c', 'x')",
		"DELETE FROM outpost_outbox",
	}
	for i, key := range []string{"theme", "uiScale", "disabled_plugins", "claude_executable", "projects_directory", "new_session_yolo_x", "tailscale_enabled", "no.such.key", "garden.tender_resume", "editor_executable"} {
		rows = append(rows, setting(literal(key), literal(fmt.Sprint("v", i)), ""), setting(literal(key), "'copied'", "home-1"))
	}
	rows = append(rows, setting("'disabled_plugins'", "NULL", ""), setting(bytesText("theme\xff"), bytesText("\xfe"), ""), setting("'blob'", "X'00'", ""))
	return []scenario{
		upgrading(splitStorage, "home's rows and this machine's", rows...),
		upgrading(splitStorage, "nothing of this machine"),
		upgrading(splitStorage, "a table of settings in the way", "CREATE TABLE settings_home (key TEXT)"),
		upgrading(splitStorage, "an index on a dropped column", "CREATE INDEX odd ON sessions(copied_from)"),
		upgrading(splitStorage, "a view in the way", "CREATE VIEW odd AS SELECT copied_from FROM sessions"),
		upgrading(splitStorage, "no table of approval rules", "DROP TRIGGER IF EXISTS outpost_copy_approval_rule_insert", "DROP TABLE approval_rules"),
		upgrading(splitStorage, "a legacy name that is a view", "DROP TABLE supervised_parks", "CREATE VIEW supervised_parks AS SELECT 1"),
	}
}

func shown(id, view string) string {
	return `{"type":"tile","tile_id":"` + id + `","tile_kind":"markdown","tile_params":"{\"view\":\"` + view + `\"}"}`
}

func nested(levels int, leaf string) string {
	var tree strings.Builder
	for i := range levels {
		fmt.Fprintf(&tree, `{"type":"split","split_id":"s%d","direction":"vertical","ratio":0.5,"children":[{"type":"pane","pane_id":"p%d"},`, i, i)
	}
	return tree.String() + leaf + strings.Repeat("]}", levels)
}

func viewDesktop(id, tree, active, focus string) string {
	return desktop(literal(id), "p", id, bytesText(tree), literal(active), bytesText(focus))
}

func viewTileScenarios() []scenario {
	moduleTile := `{"type":"tile","tile_id":"tile-module-about-attn","tile_kind":"module","tile_params":"{\"module\":\"about\",\"screen\":\"attn\"}"}`
	tabbed := `{"type":"tile","tile_id":"tabbed","tile_kind":"markdown","tile_params":"{\"view\":\"sessions\"}","tile_session_id":"s9","show_requests":2,"tabs":[{"id":"a","url":"u1","title":"<t>","pinned":false},{"id":"b","url":"u2","pinned":false}],"tab_shown":1,"wanted_cols":80,"window":{"x":1.5,"y":1e21,"width":100,"height":1e-7}}`
	rows := []string{
		viewDesktop("replaced", split("s-vertical", "vertical", "0.3", shown("t1", "attn"), pane("p1")), "t1", `["t1","p1","t1"]`),
		viewDesktop("already", split("s-horizontal", "horizontal", "0.3", shown("t1", "attn"), moduleTile), "t1", `["t1","tile-module-about-attn"]`),
		viewDesktop("emptied", shown("t1", "custom"), "t1", `["t1"]`),
		viewDesktop("nested", split("s-vertical", "vertical", "0.3", split("s-horizontal", "horizontal", "0.3", tabbed, pane("p1")), split("s-horizontal", "horizontal", "0.3", shown("t2", "pull-requests"), shown("t3", "gone"))), "t3", `["t3","x","t2","tabbed","p1","p1"]`),
		viewDesktop("twice", split("s-vertical", "vertical", "0.3", shown("t1", "attn"), shown("t2", "attn")), "t2", "[]"),
		viewDesktop("kept", split("s-vertical", "vertical", "0.3", pane("view"), pane("p2")), "gone", `["gone", "gone"]`),
		viewDesktop("unshown", split("s-vertical", "vertical", "0.3", `{"type":"tile","tile_id":"m","tile_kind":"markdown","tile_params":"{\"view\":5}"}`, `{"type":"tile","tile_id":"n","tile_kind":"browser","tile_params":"{\"view\":\"attn\"}"}`), "m", "null"),
		viewDesktop("odd params", split("s-vertical", "vertical", "0.3", `{"type":"tile","tile_id":"m","tile_kind":"markdown","tile_params":"{\"VIEW\":\"attn\",\"view\":null,\"x\":1e999}"}`, `{"type":"tile","tile_id":"n","tile_kind":"markdown","tile_params":"{\"view\":\"x\",\"View\":{}}"}`), "m", "[null]"),
		viewDesktop("cased", `{"TYPE":"split","Split_ID":"s","DIRECTION":"vertical","children":[{"type":"pane","pane_id":"a","ratio":0.5},{"type":"tile","tile_id":"old"}],"children":[{"Type":"tile","TILE_ID":"t","tile_kind":"markdown","Tile_Params":"{\"view\":\"attn\"}","ratio":null,"window":{"x":1},"window":{"y":2},"nope":1e999,"accordion":null}],"type":null,"ratio":0,"tabs":null}`, "t", "[]"),
		viewDesktop("columns", `{"type":"split","split_id":"r","direction":"vertical","ratio":0.25,"ratio_locked":true,"ratio_mode":"preferred","children":[`+pane("a")+`,{"type":"split","split_id":"r2","direction":"vertical","ratio":0.5,"children":[{"type":"tile","tile_id":"mid","tile_kind":"markdown","tile_params":"{\"view\":\"x\"}","wanted_cols":90,"wanted_area_cols":200,"accordion":true},`+pane("c")+`]}]}`, "mid", `["mid","c","a"]`),
		viewDesktop("stacked", split("s-horizontal", "horizontal", "0.3", shown("top", "x"), split("s-horizontal", "horizontal", "0.3", pane("below"), pane("last"))), "top", "[]"),
		viewDesktop("bytes", "{\"type\":\"tile\",\"tile_id\":\"t\xff\",\"tile_kind\":\"markdown\",\"tile_params\":\"{\\\"view\\\":\\\"attn\\\"}\"}", "t", "[\"t\xff\"]"),
		viewDesktop("blank", "   ", "", "[]"),
		viewDesktop("null tree", "null", "\"view\"", "[]"),
		viewDesktop("lone word", `{"type":"pane","pane_id":"view"}`, "view", "[]"),
	}
	found := []scenario{
		upgrading(viewTiles, "views leave", rows...), upgrading(viewTiles, "no desktops"),
		upgrading(viewTiles, "a deep tree", viewDesktop("deep", nested(4000, shown("t", "attn")), "t", "[\"t\"]")),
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
		found = append(found, upgrading(viewTiles, fmt.Sprintf("bad tree %d", i), viewDesktop("d", marked, "", "[]")))
	}
	for i, focus := range []string{"", "x", `{"a":1}`, "[1]", `["a",{}]`, "5", `"a"`, "[\"a\"] x"} {
		found = append(found, upgrading(viewTiles, fmt.Sprintf("bad focus %d", i), viewDesktop("d", shown("t", "attn"), "t", focus)))
	}
	return append(found, upgrading(viewTiles, "desktop without an id", desktop("NULL", "p", "a", `'"\"view\""'`, "''", "'[]'")))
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
		name: fmt.Sprintf("%d %s", droppedViews, name), mode: fmt.Sprintf("to:%d", droppedViews), env: env,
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
		upgrading(droppedViews, "no table of attachments", "DROP TABLE attachments"),
		upgrading(droppedViews, "no table of documents", "DROP TABLE document_collections"),
		upgrading(droppedViews, "a view named as a table of views", "DROP TABLE view_sends", "CREATE VIEW view_sends AS SELECT 1"),
		upgrading(droppedViews, "documents that are a view", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (21, 'views/p', 'a', '[]', 'x')", "CREATE VIEW doc_21 AS SELECT 1"),
	}
}

func ask(id, session, address, answered string) string {
	return fmt.Sprintf("INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, answered_at, host) VALUES (%s, %s, %s, 's', 'm', 'b', 'c', %s, 'h')", literal(id), literal(session), literal(address), literal(answered))
}

func askDraft(id, generationSQL, draftSQL string) string {
	return fmt.Sprintf("INSERT INTO ask_drafts (ask_id, generation, draft, updated_at) VALUES (%s, %s, %s, '%s')", literal(id), generationSQL, draftSQL, stored)
}

func annotationDraft(session, marksSQL, note string, generation, tombstone int) string {
	return fmt.Sprintf("INSERT INTO session_annotation_drafts (session_id, annotations_json, generation, tombstone_generation, updated_at, note) VALUES (%s, %s, %d, %d, '%s', %s)", literal(session), marksSQL, generation, tombstone, stored, note)
}

func draftScenarios() []scenario {
	who := slices.Concat(declared(3, "core/garden", "seeds", "[]", ""), []string{
		hostedSession("s1", thisMachine, "", "p1", "/d"), hostedSession("s2", thisMachine, "", "", "/d"), hostedSession("s<é>", thisMachine, "", "p2", "/d"),
		"INSERT INTO crew_members (member_key, profile_id) VALUES ('mia', 'p3')",
		document(3, "seeded", `'{"profile_id":"p4"}'`), document(3, "unowned", "'{}'"),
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
	found := []scenario{upgrading(drafts, "drafts move", rows...), upgrading(drafts, "no drafts"), upgrading(drafts, "no seeds collection", ask("a", "s", "seed:x", ""), askDraft("a", "1", "'{}'"))}
	for i, marks := range []string{"", "x", "[", "[1]x", "{a:1}", "5", `"é"`, "null", "[]", "[\"\xff\"]", " {\"<\":1e999} "} {
		found = append(found, upgrading(drafts, fmt.Sprintf("annotations %d", i), hostedSession("s1", thisMachine, "", "p1", "/d"), annotationDraft("s1", bytesText(marks), "''", 1, 1)))
	}
	broken := func(name string, more ...string) scenario {
		return upgrading(drafts, name, append(append([]string(nil), who...), more...)...)
	}
	return append(found,
		broken("draft already there", ask("a", "s1", "x", ""), askDraft("a", "1", "'{}'"), "INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES ('p1', 'ask', 'a', 1, '{}', 'x')"),
		broken("generation that is no number", ask("a", "s1", "x", ""), askDraft("a", "'many'", "'{}'")),
		broken("annotations without a generation", "ALTER TABLE session_annotation_drafts RENAME TO old", "CREATE TABLE session_annotation_drafts (session_id TEXT, annotations_json TEXT, generation, tombstone_generation, updated_at TEXT, note TEXT)", "INSERT INTO session_annotation_drafts VALUES ('s1', '[]', NULL, 1, 'x', 'n')"),
		broken("annotations without a note", "ALTER TABLE session_annotation_drafts RENAME TO old", "CREATE TABLE session_annotation_drafts (session_id TEXT, annotations_json TEXT, generation, tombstone_generation, updated_at TEXT, note TEXT)", "INSERT INTO session_annotation_drafts VALUES ('s1', '[1]', 1, 1, 'x', NULL)"),
		broken("no table of drafts of asks", "DROP TRIGGER ask_drafts_die_with_their_ask", "DROP TABLE ask_drafts"),
		broken("no table of annotations", "DROP TABLE session_annotation_drafts"),
		broken("no trigger of chats", "DROP TRIGGER chat_drafts_die_with_their_chat"),
		upgrading(drafts, "bad seed fields", declared(3, "core/garden", "seeds", "{", "")...),
	)
}
