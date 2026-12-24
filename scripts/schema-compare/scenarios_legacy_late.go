package main

import (
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/store"
)

func late(version int, name string, run ...string) scenario {
	return scenario{
		name:  fmt.Sprintf("late %d %s", version, name),
		setup: then(at(store.HomeDBFileName, version-1), on(store.HomeDBFileName, run...)),
		mode:  fmt.Sprintf("to:%d", version),
	}
}

func text(raw string) string {
	return fmt.Sprintf("CAST(X'%x' AS TEXT)", raw)
}

func quoted(value string) string {
	return "'" + strings.ReplaceAll(value, "'", "''") + "'"
}

func session(id, label string, rest ...string) string {
	columns, values := "id, label, directory, state_since, state_updated_at, last_seen", quoted(id)+", "+quoted(label)+", '/tmp', '2025-01-02T03:04:05Z', '2025-02-03T04:05:06Z', '2025-03-04T05:06:07Z'"
	for i := 0; i+1 < len(rest); i += 2 {
		if rest[i] == "last_seen" {
			values = strings.Replace(values, "'2025-03-04T05:06:07Z'", rest[i+1], 1)
			continue
		}
		columns += ", " + rest[i]
		values += ", " + rest[i+1]
	}
	return "INSERT INTO sessions (" + columns + ") VALUES (" + values + ")"
}

func collection(id int, namespace, name, fields string, generated ...string) []string {
	columns := ""
	for _, field := range generated {
		columns += fmt.Sprintf(", \"f_%s\" TEXT GENERATED ALWAYS AS (json_extract(body, '$.%s')) VIRTUAL", field, field)
	}
	made := []string{
		fmt.Sprintf("INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (%d, '%s', '%s', %s, '2025-01-01T00:00:00Z')", id, namespace, name, quoted(fields)),
		fmt.Sprintf("CREATE TABLE doc_%d (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL%s) WITHOUT ROWID", id, columns),
	}
	for _, field := range generated {
		made = append(made, fmt.Sprintf("CREATE INDEX \"doc_%d_f_%s\" ON doc_%d (\"f_%s\", id)", id, field, id, field))
	}
	return made
}

func document(collection int, id, body string) string {
	return fmt.Sprintf("INSERT INTO doc_%d (id, body, created_at, updated_at) VALUES (%s, %s, '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')", collection, quoted(id), body)
}

func all(parts ...[]string) []string {
	var joined []string
	for _, part := range parts {
		joined = append(joined, part...)
	}
	return joined
}

func legacyLateScenarios() []scenario {
	return slices.Concat(
		lateTicketScenarios(),
		lateColumnScenarios(),
		lateAutoModeScenarios(),
		lateGardenScenarios(),
		lateMailboxScenarios(),
		lateAutomationScenarios(),
		lateSessionScenarios(),
		lateProfileSchemaScenarios(),
		lateConversionScenarios(),
		lateDesktopScenarios(),
	)
}

func lateTicketScenarios() []scenario {
	rows := []string{
		"INSERT INTO tickets (id, title, status, assignee, created_at, updated_at) VALUES ('t1', 'one', 'open', 'sess-a', 'T1', 'T1')",
		"INSERT INTO ticket_role_owners (role, ticket_id, created_at) VALUES ('chief', 't1', 'T1'), ('other', 't1', 'T2'), ('', 't1', 'T3')",
		"INSERT INTO ticket_events (ticket_id, kind, author, created_at) VALUES ('t1', 'created', 'sess-a', 'T1'), ('t1', 'assigned', 'sess-b', 'T2'), ('t1', 'commented', 'sess-c', 'T1'), ('t1', 'status_changed', 'sess-d', 'T3'), ('t1', 'created', 'sess-e', 'T9')",
		"INSERT INTO ticket_subscriptions (identity, ticket_id, created_at) VALUES ('sess-a', 't1', 'T1'), ('sess-b', 't1', 'T7'), ('sess-d', 't1', 'T3'), ('sess-e', 't1', 'T9')",
	}
	return []scenario{
		late(99, "role-acted events", rows...),
		late(99, "role column already there", append([]string{"ALTER TABLE ticket_events ADD COLUMN author_role TEXT NOT NULL DEFAULT ''"}, rows...)...),
		late(99, "no role owners table", "DROP TABLE ticket_role_owners"),
		late(100, "severity", "INSERT INTO notifications (id, kind, created_at) VALUES ('n1', 'k', 'now')"),
		late(100, "severity already there", "ALTER TABLE notifications ADD COLUMN severity TEXT"),
		late(101, "dispatch messages dropped", "PRAGMA foreign_keys = OFF", "INSERT INTO chief_of_staff_dispatch_messages (id, dispatch_id, sender_session_id, target_session_id, content, created_at) VALUES ('m', 'd', 's', 't', 'c', 'now')"),
		late(104, "parks"),
	}
}

func lateColumnScenarios() []scenario {
	ticketAttention := "INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES ('s', 'l', '/d', 'a', 'b', 'c')"
	return []scenario{
		late(106, "session cost column", ticketAttention),
		late(106, "session cost column already there", "ALTER TABLE sessions ADD COLUMN session_cost_json BLOB"),
		late(107, "delivery seq"),
		late(107, "delivery seq already there", "ALTER TABLE ticket_delivery_attention ADD COLUMN delivered_through_seq TEXT"),
		late(107, "delivery table missing", "DROP TABLE ticket_delivery_attention"),
		late(109, "auto mode tables"),
		late(110, "denial rule", "INSERT INTO automode_denials (created_at) VALUES ('now')"),
		late(111, "one pending ask", "INSERT INTO automode_proposals (kind, value, proposed_by, created_at, state) VALUES ('rule', 'v', 'a', 'now', 'pending'), ('rule', 'v', 'a', 'now', 'discarded')"),
		late(111, "duplicate pending ask", "INSERT INTO automode_proposals (kind, value, proposed_by, created_at) VALUES ('rule', 'v', 'a', 'now'), ('rule', 'v', 'a', 'now')"),
		late(114, "single models", "INSERT INTO automode_config (id, classifier_model, escalation_model) VALUES (1, 'a \"b\" <c>', '')"),
		late(114, "lists already there", "ALTER TABLE automode_config ADD COLUMN classifier_models TEXT NOT NULL DEFAULT '[]'", "ALTER TABLE automode_config ADD COLUMN escalation_models TEXT", "INSERT INTO automode_config (id, classifier_model, escalation_model, classifier_models, escalation_models) VALUES (1, 'x', 'y', '[\"kept\"]', '')"),
		late(114, "single already gone", "ALTER TABLE automode_config DROP COLUMN classifier_model", "INSERT INTO automode_config (id, escalation_model) VALUES (1, "+text("bad\xffname")+")"),
		late(117, "provenance indexes"),
		late(118, "font scale moves", "INSERT INTO settings (key, value) VALUES ('ticketBoardScale', '1.25')"),
		late(118, "font scale kept", "INSERT INTO settings (key, value) VALUES ('ticketBoardScale', '1.25'), ('gardenScale', NULL)"),
		late(119, "baseline cycle"),
		late(120, "watches"),
		late(121, "model request stamps", session("a", "a"), session("b", "b")),
		late(121, "model request stamps already there", "ALTER TABLE sessions ADD COLUMN last_model_request_at TEXT", session("a", "a", "last_model_request_at", "NULL"), session("b", "b", "last_model_request_at", "''"), session("c", "c", "last_model_request_at", "'kept'")),
		late(122, "recovery journal"),
		late(123, "transcript path", session("a", "a")),
		late(127, "pull requests"),
		late(128, "status cursor"),
		late(129, "exit screens"),
		late(130, "tombstones", session("a", "a", "closed_intentionally_at", "'then'"), session("b", "b")),
		late(131, "driver columns", "ALTER TABLE sessions DROP COLUMN agent_driver_run_id", session("a", "a")),
		late(133, "unread index"),
		late(134, "workspace context removed",
			"INSERT INTO settings (key, value) VALUES ('workspace_keeper_compact', '1'), ('notebook.cron.timezone', 'x'), ('kept', 'y')",
			"INSERT INTO jobs (id, kind, state, scheduled_at, created_at, updated_at) VALUES ('j1', 'compact_context', 's', 'n', 'n', 'n'), ('j2', 'kept', 's', 'n', 'n', 'n')",
			"INSERT INTO tasks (id, kind, subject, state, next_attempt_at, created_at, updated_at) VALUES ('t1', 'notebook_cron', 'x', 's', 'n', 'n', 'n'), ('t2', 'kept', 'x', 's', 'n', 'n', 'n')"),
		late(135, "closed columns", session("a", "a")),
		late(135, "one closed column there", "ALTER TABLE sessions ADD COLUMN closed_by TEXT", session("a", "a", "closed_by", "NULL")),
		late(136, "worktree state", "INSERT INTO worktrees (path, branch, main_repo, created_at) VALUES ('/p', 'b', '/m', 'now')"),
		late(136, "worktree column there", "ALTER TABLE worktrees ADD COLUMN dirty TEXT"),
		late(137, "repository", session("a", "a", "main_repo", "'/repo'"), session("b", "b"), session("c", "c", "main_repo", text("/r\xffp"))),
		late(137, "repository already there", "ALTER TABLE sessions ADD COLUMN repository TEXT NOT NULL DEFAULT ''", session("a", "a", "main_repo", "'/repo'")),
		late(138, "delegation preferences"),
		late(141, "driver transcript", session("a", "a")),
		late(142, "recovery facts", "ALTER TABLE delegation_operations ADD COLUMN branch TEXT"),
		late(143, "handover"),
		late(144, "parents"),
		late(146, "guardian", "INSERT INTO automode_config (id) VALUES (1)"),
		late(147, "diagnostics", "INSERT INTO notifications (id, kind, created_at) VALUES ('n1', 'k', 'now')"),
		late(148, "seed events",
			"INSERT INTO agent_mailbox_items (id, recipient_session_id, kind, created_at, coalesce_key) VALUES ('a', 'r', 'garden_seed', 'n', '1'), ('b', 'r', 'peer_message', 'n', '2')",
			"INSERT INTO agent_mailbox_items (id, recipient_session_id, kind, created_at, notified_at, read_at, coalesce_key) VALUES ('c', 'r', 'garden_seed', 'n', 'n', 'n', '3')"),
		late(149, "delegation index"),
		late(150, "readiness"),
		late(151, "instances", "INSERT INTO endpoints (id, name, ssh_target, profile, created_at, updated_at) VALUES ('e', 'n', 't', 'dev', 'c', 'u')", "INSERT INTO profile_roles (role, session_id) VALUES ('chief_of_staff', 's')"),
		late(151, "instances already named", "CREATE TABLE instance_roles (role TEXT)", "ALTER TABLE endpoints ADD COLUMN instance TEXT"),
		late(154, "launch stamps", session("a", "a", "state", "'launching'"), session("b", "b"), session("c", "c", "state", "'launching'", "closed_at", "'x'")),
		late(156, "todos dropped", session("a", "a", "todos", "'[]'")),
		late(156, "todos gone", "ALTER TABLE sessions DROP COLUMN todos"),
	}
}

func lateAutoModeScenarios() []scenario {
	promoted := "INSERT INTO automode_proposals (kind, value, state, created_at) VALUES ('model', 'm', 'promoted', 'now')"
	lists := func(classifier, escalation string) string {
		return "INSERT INTO automode_config (id, classifier_models, escalation_models) VALUES (1, " + classifier + ", " + escalation + ")"
	}
	found := []scenario{
		late(124, "no config row", promoted),
		late(124, "promoted models", promoted, lists(quoted("[\" a \",\"b\",\"a\",\"\",null,\"<c>&\",\"\\n\"]"), quoted("[\"b\",\"d é\"]"))),
		late(124, "models never promoted", lists(quoted("[\"a\"]"), quoted("not json"))),
		late(124, "models already set", "ALTER TABLE automode_config ADD COLUMN models TEXT NOT NULL DEFAULT '[]'", promoted, lists(quoted("[\"a\"]"), "''"), "UPDATE automode_config SET models = '[\"mine\"]'"),
		late(124, "models empty string", "ALTER TABLE automode_config ADD COLUMN models TEXT NOT NULL DEFAULT '[]'", promoted, lists(quoted("[\"a\"]"), "'null'"), "UPDATE automode_config SET models = ''"),
		late(124, "no models chosen", promoted, lists("'[]'", "''")),
		late(124, "one list missing", "ALTER TABLE automode_config DROP COLUMN escalation_models"),
		late(124, "one list missing with a row", promoted, "ALTER TABLE automode_config DROP COLUMN escalation_models", "INSERT INTO automode_config (id) VALUES (1)"),
		late(124, "list is a number", promoted, lists("5", "''")),
		late(124, "list is a blob", promoted, lists("X'5b2261225d'", "''")),
		late(124, "list column null", "ALTER TABLE automode_config DROP COLUMN classifier_models", "ALTER TABLE automode_config ADD COLUMN classifier_models TEXT", "INSERT INTO automode_config (id) VALUES (1)"),
	}
	for name, broken := range map[string]string{
		"truncated": "[\"a\"", "trailing comma": "[\"a\",]", "trailing text": "[] x", "object": "{}", "string": "\"a\"", "number element": "[\"a\",1]", "object element": "[{}]",
		"bad literal": "[tru]", "bad number": "[01]", "bare minus": "[-]", "dot": "[1.]", "bad escape": "[\"\\x\"]", "short unicode": "[\"\\u12\"]", "unicode not hex": "[\"\\u12zz\"]",
		"control character": "[\"a\tb\"]", "not utf8 outside": "[\xff]", "quote outside": "['a']", "only space": "  ", "missing colon": "{\"a\" 1}", "missing name": "{1:2}", "after member": "{\"a\":1 2}",
		"after element": "[1 2]", "open string": "[\"ab", "cut rune": "[\"\xe2\x80", "rune outside": "é", "escape not utf8": "[\"\\\xff\"]", "object in object": "{\"a\":{\"b\":}}",
	} {
		found = append(found, late(124, "list "+name, promoted, lists(text(broken), "''")))
	}
	for _, depth := range []int{10000, 10001} {
		nested := strings.Repeat("[", depth) + strings.Repeat("]", depth)
		found = append(found, late(124, fmt.Sprintf("list nested %d deep", depth), promoted, lists(quoted(nested), "''")))
	}
	environment := func(value string) string {
		return "INSERT INTO automode_config (id, environment) VALUES (1, " + value + ")"
	}
	found = append(found,
		late(125, "no row"),
		late(125, "notes", environment(quoted("[\"one\",\"  \",\"\",null,\"two <a> & b\",\"  padded  \",\"\\u2028 \\ud800 é\"]"))),
		late(125, "note not utf8", environment(text("[\"a\xff\xfeb\"]"))),
		late(125, "empty", environment("'  '")),
		late(125, "null list", environment("'null'")),
		late(125, "not a list", environment("'{}'")),
		late(125, "number line", environment("'[\"a\",2]'")),
		late(125, "not json", environment("'nope'")),
		late(125, "environment is a number", environment("7")),
		late(125, "no environment column", "ALTER TABLE automode_config DROP COLUMN environment"),
	)
	globs := func(allow, deny string, rest ...string) []string {
		return append([]string{"INSERT INTO automode_config (id, allow_patterns, hard_deny) VALUES (1, " + quoted(allow) + ", " + quoted(deny) + ")"}, rest...)
	}
	proposals := "INSERT INTO automode_proposals (kind, value, state, created_at) VALUES ('model', 'm', 'pending', 'n'), ('rule', 'r', 'pending', 'n'), ('host', 'h', 'pending', 'n'), ('allow', 'a', 'pending', 'n'), ('allow', 'b', 'promoted', 'n')"
	found = append(found,
		late(140, "globs", globs("[\"git status\",\"git log *\",\"*\",\"\",\"rm -rf *.tmp\",\"a?b\",\"  spaced   out  \",\"attn automode env\",\"attn automode policy *\",\"attn automode host list\",null,\"<x> & y\"]",
			"[\"sudo *\",\"attn automode rule remove\",\"dd if=*\",\"curl é\"]", proposals)...),
		late(140, "only shipped globs", globs("[\"attn automode env\"]", "[]")...),
		late(140, "no globs", globs("", "null", proposals)...),
		late(140, "rules already set", globs("[\"ls\"]", "[]", "ALTER TABLE automode_config ADD COLUMN rules TEXT NOT NULL DEFAULT '[]'", "UPDATE automode_config SET rules = ' [{}] '")...),
		late(140, "rules blank", globs("[\"ls\"]", "[]", "ALTER TABLE automode_config ADD COLUMN rules TEXT NOT NULL DEFAULT '[]'", "UPDATE automode_config SET rules = '   '")...),
		late(140, "allow is not a list", globs("{}", "[]")...),
		late(140, "deny is damaged", globs("[\"ls\"]", "[\"a\"")...),
		late(140, "one glob column", "ALTER TABLE automode_config DROP COLUMN allow_patterns"),
		late(140, "no glob columns", "ALTER TABLE automode_config DROP COLUMN allow_patterns", "ALTER TABLE automode_config DROP COLUMN hard_deny", proposals),
		late(140, "no config row", proposals),
		late(140, "no config table", "DROP TABLE automode_config"),
	)
	return found
}

func lateGardenScenarios() []scenario {
	seeds := collection(7, "core/garden", "seeds", "[{\"name\":\"title\",\"type\":\"string\"}]")
	seeded := func(bodies ...string) []string {
		made := append([]string{}, seeds...)
		for i, body := range bodies {
			made = append(made, document(7, fmt.Sprintf("s-%06d", i), body))
		}
		return made
	}
	long := strings.Repeat("abcdefghij", 6) + " " + strings.Repeat("k", 39) + " tail"
	found := []scenario{
		late(126, "no seeds collection"),
		late(126, "slugs", seeded(
			quoted("{\"title\":\"The fix of the thing in a very long list of many words here\",\"step_slug\":\"the-fix-of\"}"),
			quoted("{ \"title\" : \"Fix it\" , \"step_slug\" : \"stale\", \"n\": 1.50e+00, \"html\":\"<a>&\", \"esc\":\"\\u0041\\/\", \"z\": { \"b\" : [ 1 , 2 ] , \"b\": -0.0 }, \"A\":true}"),
			quoted("{\"title\":\"Fix it\"}"),
			quoted("{\"title\":\"of the and\",\"step_slug\":7}"),
			quoted("{\"title\":5,\"step_slug\":null}"),
			quoted("{\"Title\":\"Upper key\",\"title\":null}"),
			quoted("{\"title\":\"first\",\"title\":\"Second Wins\",\"é\":\"\\u2028\",\"< k >\":1}"),
			quoted("{\"title\":\"Éclair ÄÖ 東京 İstanbul\"}"),
			quoted("{\"title\":"+"\""+long+"\"}"),
			quoted("{}"),
			quoted("[1]"),
			quoted("not json"),
			quoted("\"text\""),
			quoted("{\"title\":\"kept\",\"step_slug\":\"kept\"}"),
			text("{\"title\":\"bad\xffname\",\"raw\":\"\xfe\",\"k\xff\":1,\"line\":\"\xe2\x80\xa8\"}"),
		)...),
		late(126, "body null", append(seeded(), "CREATE TABLE doc_copy (id TEXT, body TEXT, rev INTEGER, updated_at TEXT)", "DROP TABLE doc_7", "ALTER TABLE doc_copy RENAME TO doc_7", "INSERT INTO doc_7 VALUES ('a', NULL, 1, 'u')")...),
		late(126, "no seed table", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[]', 'u')"),
		late(126, "collection id is text", "DROP TABLE document_collections", "CREATE TABLE document_collections (id, namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)", "INSERT INTO document_collections (id, namespace, collection) VALUES ('seven', 'core/garden', 'seeds')"),
	}
	dispatches := collection(8, "core/garden", "dispatches", "[]")
	watching := func(bodies ...string) []string {
		made := all(seeds, dispatches, []string{document(7, "s-planted", quoted("{}"))})
		for i, body := range bodies {
			made = append(made, document(8, fmt.Sprintf("d%d", i), body))
		}
		return made
	}
	found = append(found,
		late(139, "no garden"),
		late(139, "no seeds", dispatches...),
		late(139, "watches", append(watching(
			quoted("{\"dispatcher_session\":\"w1\",\"crown\":\"s-planted\"}"),
			quoted("{\"dispatcher_session\":\"w1\",\"crown\":\"s-planted\",\"extra\":1}"),
			quoted("{\"dispatcher_session\":\"w2\",\"crown\":\"s-missing\"}"),
			quoted("{\"dispatcher_session\":\"w3\",\"crown\":\"s-planted\",\"from_chief\":true,\"agent\":null}"),
			quoted("{\"session_id\":\"s\",\"dispatcher_session\":\"w4 <é>\",\"crown\":\"s-planted\"}"),
			quoted("{\"dispatcher_session\":\"\",\"crown\":\"s-planted\"}"),
			quoted("{\"crown\":\"s-planted\"}"),
			quoted("null"),
		), "INSERT INTO garden_seed_watches VALUES ('w1', 's-planted', 'before')")...),
		late(139, "unreadable dispatch", watching(quoted("{\"dispatcher_session\":\"w1\",\"crown\":\"s-planted\"}"), quoted("{"))...),
		late(139, "empty dispatch", watching("''")...),
	)
	return found
}

func lateMailboxScenarios() []scenario {
	messages := []string{
		"INSERT INTO agent_messages (id, sender_session_id, target_session_id, content, created_at, delivered_at) VALUES ('m1', 'a', 'b', 'hello', '1', ''), ('m2', 'a', 'b', 'bell', '2', '3'), ('m3', '', 'b', 'upkeep', '4', '5'), ('m4', 'a', 'c', " + text("x\xff") + ", '6', '')",
		"INSERT INTO garden_seed_bells (watcher_session_id, seed_id, event_kind, message_id, created_at) VALUES ('b', 's-1', 'wilted', 'm2', '2'), ('b', 's-2', 'k', 'gone', '2')",
	}
	return []scenario{
		late(132, "messages split", messages...),
		late(132, "already migrated", "DROP TABLE agent_messages", "CREATE TABLE agent_mailbox_items (id TEXT)"),
		late(132, "neither table", "DROP TABLE agent_messages"),
		late(132, "no bells table", "DROP TABLE garden_seed_bells"),
		late(168, "inbox",
			"INSERT INTO agent_mailbox_items (id, recipient_session_id, kind, created_at, notified_at, read_at, coalesce_key, prompt) VALUES ('a', 'r', 'k', '1', '', '', '', 'p'), ('b', 'r', 'k', '2', '3', '', 'key', ''), ('c', 'r', 'k', '3', '4', '5', 'key', ''), ('d', 'q', 'k', '4', '2', '', '', '')",
			"INSERT INTO pull_request_watches (session_id, pr_id, mode, created_at) VALUES ('s', 'p', 'm', 'c')",
			"INSERT INTO presentations (id, session_id, title, kind, repo_path, created_at) VALUES ('p', 's', 't', 'k', '/r', 'c')",
			"INSERT INTO jobs (id, kind, state, scheduled_at, created_at, updated_at) VALUES ('j1', 'reconcile', 's', 'n', 'n', 'n'), ('j2', 'kept', 's', 'n', 'n', 'n')"),
		late(168, "inbox table there", "CREATE TABLE inbox_items (id TEXT)"),
	}
}

func lateAutomationScenarios() []scenario {
	ticket := func(id, run string) string {
		return fmt.Sprintf("INSERT INTO tickets (id, title, status, created_at, updated_at, automation_run_id) VALUES ('%s', 't', 'open', 'n', 'n', %s)", id, run)
	}
	definition := func(id, created, spec string) string {
		return fmt.Sprintf("INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at) VALUES ('%s', 'name', 1, 1, %s, '%s', 'u')", id, spec, created)
	}
	occurrence := func(id, definition string) string {
		return fmt.Sprintf("INSERT INTO automation_occurrences (id, definition_id, provider, occurrence_key, observed_at, payload_json, created_at) VALUES ('%s', '%s', 'p', '%s', 'o', '{}', 'c')", id, definition, id)
	}
	run := func(id, definition, ticket, session, created string) string {
		return fmt.Sprintf("INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, workspace_id, pane_id, created_at, updated_at) VALUES ('%s', '%s', 'o-%s', 1, '{}', 's', '%s', '%s', 'w', 'p', '%s', 'u')", id, definition, id, ticket, session, created)
	}
	binding := func(id, definition, ticket, session, created string) string {
		return fmt.Sprintf("INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, workspace_id, pane_id, created_at, updated_at) VALUES ('%s', '%s', '%s', '%s', '%s', 'w', 'p', '%s', 'u')", id, definition, id, ticket, session, created)
	}
	rows := []string{
		definition("def-b", "2", "'{\"id\":\"def-b\",\"name\":\"b\"}'"), definition("def-a", "1", "'{\"id\":\"def-a\"}'"),
		occurrence("o-r1", "def-a"), occurrence("o-r2", "def-a"), occurrence("o-r3", "def-b"), occurrence("o-r4", "def-b"), occurrence("o-r5", "def-a"),
		ticket("k1", "'r1'"), ticket("k2", "NULL"), ticket("k3", "NULL"),
		run("r1", "def-a", "k1", "sess-crowned", "1"), run("r2", "def-a", "k2", "sess-none", "2"), run("r3", "def-b", "k3", "sess-x", "3"), run("r4", "def-b", "k4", "sess-x", "4"), run("r5", "def-a", "k2", "sess-none", "0"),
		binding("b1", "def-a", "k1", "sess-crowned", "1"), binding("b2", "def-a", "k2", "sess-none", "2"), binding("b3", "def-b", "k9", "sess-z", "3"),
		"INSERT INTO automation_provider_cursors (definition_id, provider, scope, observed_at) VALUES ('def-a', 'p', 's', 'o')",
		"INSERT INTO automation_review_request_edges (definition_id, subject_key, host, last_observed_at, updated_at) VALUES ('def-b', 's', 'h', 'o', 'u')",
	}
	dispatches := collection(8, "core/garden", "dispatches", "[]")
	seeds := collection(7, "core/garden", "seeds", "[]")
	crowned := []string{document(8, "sess-crowned", quoted("{\"crown\":\"s-crown1\"}")), document(8, "sess-z", quoted("{}"))}
	found := []scenario{
		late(145, "no garden", rows...),
		late(145, "crowned runs", all(dispatches, seeds, crowned, rows)...),
		late(145, "no rows"),
		late(145, "no runs table", "DROP TABLE automation_runs"),
		late(145, "binding without a ticket id", "ALTER TABLE automation_continuity_bindings DROP COLUMN ticket_id"),
		late(145, "binding id is null", definition("def-a", "1", "'{}'"), "DROP TABLE automation_continuity_bindings", "CREATE TABLE automation_continuity_bindings (id TEXT, definition_id TEXT, continuity_key TEXT, ticket_id TEXT, session_id TEXT, workspace_id TEXT, pane_id TEXT, status TEXT DEFAULT 'active', created_at TEXT, updated_at TEXT)", "INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, created_at) VALUES (NULL, 'def-a', 'k', 't', 's', 'c')"),
	}
	converted := []string{
		definition("def-b", "2", "'{\"id\":\"def-b\",\"name\":\"b <x>\"}'"), definition("def-a", "1", "'{ \"id\" : \"def-a\" }'"), definition("def-c", "1", "'{}'"),
		occurrence("o-r1", "def-a"), occurrence("o-r2", "def-b"), occurrence("o-orphan", "def-gone"),
		run("r1", "def-a", "k1", "s", "1"), run("r2", "def-b", "k2", "s", "2"),
		binding("b1", "def-c", "k1", "s", "1"),
		"INSERT INTO automation_provider_cursors (definition_id, provider, scope, observed_at) VALUES ('def-a', 'p', 's', 'o')",
		"INSERT INTO automation_review_request_edges (definition_id, subject_key, host, last_observed_at, updated_at) VALUES ('def-b', 's', 'h', 'o', 'u')",
		"INSERT INTO workflow_runs (run_id, script_path, script_hash, status, created_at, updated_at) VALUES ('w', 'p', 'h', 's', 'c', 'u')",
	}
	found = append(found,
		late(159, "automations take numbers", converted...),
		late(159, "automation spec is not json", definition("def-a", "1", "'nope'")),
		late(159, "automation table missing", "DROP TABLE automation_provider_cursors"),
	)
	return found
}

func lateSessionScenarios() []scenario {
	usage := func(input int, rest string) string {
		return fmt.Sprintf("{\"input_tokens\":%d,\"output_tokens\":10,\"cache_read_input_tokens\":0,\"cache_write_5m_input_tokens\":0,\"cache_write_1h_input_tokens\":0,\"unclassified_cache_write_tokens\":0%s}", input, rest)
	}
	state := func(model, observed, ledger, rest string) string {
		return "{\"initialized\":true,\"cursor\":\"c<&>\",\"ledger\":{" + ledger + "},\"observations\":{\"o1\":{\"observation_id\":\"o1\",\"model\":\"" + model + "\",\"usage\":" + observed + "}" + rest + "}}"
	}
	cost := []string{}
	add := func(id, value string) { cost = append(cost, session(id, id, "session_cost_json", value)) }
	long := func(model string) string {
		return state(model, usage(300000, ""), "\"agent|"+model+"\":"+usage(500000, ""), "")
	}
	for _, model := range []string{"gpt-5.5", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna", "gpt-6-astra", "gpt-6-sol", "gpt-6-luna", "gpt-6.1-sol", "codex-auto-review", "claude-opus"} {
		add(model, quoted(long(model)))
	}
	add("padded-model", quoted(long(" gpt-5.5 ")))
	add("short", quoted(state("gpt-5.5", usage(272000, ""), "\"agent|gpt-5.5\":"+usage(272000, ""), "")))
	add("exact-move", quoted(state("gpt-5.5", usage(272001, ""), "\"agent|gpt-5.5\":"+usage(272001, ""), "")))
	add("more-than-there", quoted(state("gpt-5.5", usage(300000, ""), "\"agent|gpt-5.5\":"+usage(1, ""), "")))
	add("onto-tier", quoted(state("gpt-5.5", usage(300000, ",\"reported_cost_usd\":0.1"), "\"agent|gpt-5.5\":"+usage(900000, ",\"reported_cost_usd\":1.5e-7")+",\"agent|gpt-5.5|long-context\":"+usage(5, ",\"reported_cost_usd\":2e21"), "")))
	add("fast", quoted("{\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"observations\":{\"a\":{\"model\":\"gpt-5.5\",\"purpose\":\" guardian \",\"fast_mode\":true,\"usage\":"+usage(1, "")+"},\"b\":{\"model\":\"gpt-5.5\",\"fast_mode\":true,\"usage\":"+usage(2, "")+"}}}"))
	add("odd-keys", quoted("{\"ledger\":{\"gpt-5.5\":"+usage(600000, "")+",\" agent | gpt-5.5 \":"+usage(400000, "")+",\"|x|fast|long-context\":{},\"a|b|c\":null},\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("every-field", quoted("{\"Initialized\":true,\"CURSOR\":\"x\",\"usage_unavailable\":true,\"measurement_incomplete\":true,\"sources\":{\"b\":{\"cursor\":\"2\"},\"a\":{},\"a\":{\"cursor\":\"\"},\"n\":null},\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"observations\":{\"z\":{\"MODEL\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+",\"usage\":{\"output_tokens\":1}},\"n\":null},\"finalized\":[\"one\",null,\"<two>\"],\"unknown\":{\"deep\":[1,2,3]},\"cursor\":null}"))
	add("repeated-fields", quoted("{\"ledger\":{\"agent|a\":"+usage(1, "")+"},\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}},\"observations\":{\"p\":{\"model\":\"none\"}},\"finalized\":[\"a\",\"b\"],\"finalized\":[null]}"))
	add("ledger-null", quoted("{\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"ledger\":null,\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("no-ledger", quoted("{\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("empty-ledger", quoted("{\"ledger\":{},\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("not-utf8", text(state("gpt-5.5", usage(300000, ""), "\"agent|gpt-5.5\":"+usage(600000, ""), ",\"o\xff2\":{\"observation_id\":\"\xfe\",\"model\":\"m\",\"usage\":{}}")))
	for id, broken := range map[string]string{
		"blank": "  ", "null": "null", "array": "[]", "truncated": "{\"ledger\":", "wrong-type": "{\"initialized\":1}", "fraction": "{\"ledger\":{\"agent|gpt-5.5\":{\"input_tokens\":1.0}}}",
		"exponent": "{\"ledger\":{\"a|b\":{\"input_tokens\":1e3}}}", "too-big": "{\"ledger\":{\"a|b\":{\"input_tokens\":9223372036854775808}}}", "infinite": "{\"ledger\":{\"a|b\":{\"reported_cost_usd\":1e999}}}",
		"observation-array": "{\"observations\":[]}", "sources-string": "{\"sources\":\"x\"}",
	} {
		add(broken, quoted(broken))
		cost[len(cost)-1] = session(id, id, "session_cost_json", quoted(broken))
	}
	preferences := func(config string) string {
		return "INSERT INTO delegation_preferences (id, config) VALUES (1, " + config + ")"
	}
	seen := []string{}
	for i, stamp := range []string{
		"2025-01-02T03:04:05+01:00", "2025-01-02T03:04:05Z", "2025-01-02T03:04:05.123456789-08:30", "2025-01-02T03:04:05.100000000Z", "2025-01-02T3:04:05Z", "2025-01-02T3:04:05+02:00",
		"2025-01-02T03:04:05,5Z", "2025-01-02T03:04:05.1234567891234Z", "2025-01-02T03:04:05+24:00", "2025-01-02T03:04:05+23:60", "2025-01-02T03:04:05+24:61", "2025-01-02t03:04:05z",
		"2025-01-02 03:04:05", "2025-02-30T03:04:05+01:00", "2025-01-02T24:00:00+01:00", "0000-01-01T00:00:00+01:00", "9999-12-31T23:00:00-05:00", "yesterday", "", "2025-01-02T03:04:05.+01:00", "2025-01-02T03:04:05+0100",
	} {
		seen = append(seen, session(fmt.Sprintf("s%02d", i), "l", "last_seen", quoted(stamp)))
	}
	found := []scenario{
		late(152, "long-context costs", cost...),
		late(163, "sol costs", cost...),
		late(152, "cost column is null", "ALTER TABLE sessions DROP COLUMN session_cost_json", "ALTER TABLE sessions ADD COLUMN session_cost_json TEXT", session("a", "a", "session_cost_json", "X'00'")),
		late(153, "preferences carried", preferences(quoted("{\"revision\":7,\"roles\":[]}"))),
		late(153, "preferences without a revision", preferences("'{}'")),
		late(153, "preferences revision below one", preferences("'{\"revision\":-3}'")),
		late(153, "preferences revision is text", preferences("'{\"revision\":\"abc\"}'")),
		late(153, "preferences are not json", preferences(text("no\xffpe"))),
		late(153, "no preferences row"),
		late(153, "no preferences table", "DROP TABLE delegation_preferences"),
		late(155, "stamps to UTC", seen...),
		late(155, "stamp is a number", session("a", "a", "last_seen", "5")),
		late(155, "session id is null", "DROP TABLE sessions", "CREATE TABLE sessions (id TEXT, last_seen TEXT)", "INSERT INTO sessions VALUES (NULL, '2025-01-02T03:04:05+01:00')"),
	}
	apps := all(
		collection(3, "app/one", "things", "[{\"name\":\"a\",\"type\":\"string\"}]", "a"),
		collection(4, "core/garden", "seeds", "[]"),
		[]string{
			"INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (5, 'app/two', 'gone', '[]', 'u'), (6, 'App/upper', 'x', '[]', 'u')",
			"INSERT INTO bus_consumers (name) VALUES ('app:one'), ('App:two'), ('kept')",
			"INSERT INTO supervised_parks (child, parked_at) VALUES ('runtime', 'n'), ('other', 'n')",
			"INSERT INTO notifications (id, kind, source_kind, created_at) VALUES ('a', 'k', 'app', 'n'), ('b', 'k', 'app_runtime', 'n'), ('c', 'k', 'other', 'n')",
		},
	)
	found = append(found,
		late(157, "apps retired", apps...),
		late(157, "collection id is text", "DROP TABLE document_collections", "CREATE TABLE document_collections (id, namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)", "INSERT INTO document_collections (id, namespace) VALUES ('x', 'app/a')"),
		late(157, "collection id is null", "DROP TABLE document_collections", "CREATE TABLE document_collections (id, namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)", "INSERT INTO document_collections (id, namespace) VALUES (NULL, 'app/a')"),
	)
	return found
}

func lateProfileSchemaScenarios() []scenario {
	chief := func(rest ...string) []string {
		return append([]string{
			"UPDATE sessions SET profile_id = 'p1' WHERE 0",
			"INSERT INTO profiles (id, name, created_at) VALUES ('p1', 'one', 'n'), ('p2', 'two', 'n')",
		}, rest...)
	}
	kept := "INSERT INTO kept_conversations (resume_id, agent, source_path, bytes, stored_bytes, copied_at, deleted_at) VALUES ('a', 'c', '/a', 1, 1, 'n', ''), ('b', 'c', '/b', 1, 1, 'n', 'gone')"
	return []scenario{
		late(158, "profile tables", session("a", "a")),
		late(158, "profile column there", "ALTER TABLE sessions ADD COLUMN profile_id TEXT", session("a", "a")),
		late(160, "crew profiles"),
		late(161, "chief of one profile", chief(session("s", "s", "profile_id", "'p2'"), "INSERT INTO instance_roles (role, session_id) VALUES ('chief_of_staff', 's')")...),
		late(161, "chief without a profile", chief(session("s", "s"), "INSERT INTO instance_roles (role, session_id) VALUES ('chief_of_staff', 's')")...),
		late(161, "no roles table", "DROP TABLE instance_roles"),
		late(162, "workspace tables dropped", session("a", "a", "workspace_id", "'w'")),
		late(162, "indexed column stays", "CREATE INDEX extra ON delegation_operations(workspace_id)"),
		late(164, "kept conversations"),
		late(166, "pins", kept),
		late(166, "deleted by there", "ALTER TABLE kept_conversations ADD COLUMN deleted_by TEXT NOT NULL DEFAULT ''", kept, "UPDATE kept_conversations SET deleted_by = 'person' WHERE resume_id = 'b'"),
		late(167, "launch desktops", session("a", "a"), session("b", "b"), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('pane', 'desk', 'agent', 'a', 'c', 'u')"),
		late(167, "launch columns there", "ALTER TABLE sessions ADD COLUMN last_desktop_id TEXT NOT NULL DEFAULT 'kept'", "ALTER TABLE desktops ADD COLUMN empty_since TEXT", session("a", "a")),
		late(169, "successors", session("a", "a")),
		late(170, "several tiles", session("a", "a"), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at, runtime_id) VALUES ('pane', 'desk', 'agent', 'a', 'c', 'u', 'r')"),
		late(170, "several tiles without runtimes", "ALTER TABLE desktop_panes DROP COLUMN runtime_id"),
	}
}

func layoutPane(id string) string { return "{\"type\":\"pane\",\"pane_id\":\"" + id + "\"}" }

func layoutTile(id string) string {
	return "{\"type\":\"tile\",\"tile_id\":\"" + id + "\",\"tile_kind\":\"markdown\",\"tile_params\":\"/tmp/<a>&.md\"}"
}

func layoutSplit(id, direction, first, second string) string {
	return "{\"type\":\"split\",\"split_id\":\"" + id + "\",\"direction\":\"" + direction + "\",\"ratio\":0.3333333333333333,\"children\":[" + first + "," + second + "]}"
}

func workspace(id, title, rank, active, layout string) []string {
	return []string{
		fmt.Sprintf("INSERT INTO workspaces (id, title, directory, created_at, rank) VALUES (%s, %s, '/dir', '2025', %s)", id, title, rank),
		fmt.Sprintf("INSERT INTO workspace_layouts (workspace_id, active_pane_id, layout_json, updated_at) VALUES (%s, %s, %s, 'u')", id, active, layout),
	}
}

func legacyPaneRow(workspaceID, paneID, sessionID, title, updated string, rest ...string) string {
	columns := "workspace_id, pane_id, session_id, title, updated_at, kind, created_at"
	values := strings.Join([]string{workspaceID, paneID, sessionID, title, updated}, ", ") + ", 'agent', 'c'"
	for i := 0; i+1 < len(rest); i += 2 {
		columns += ", " + rest[i]
		values += ", " + rest[i+1]
	}
	return "INSERT INTO workspace_layout_panes (" + columns + ") VALUES (" + values + ")"
}

func richWorkspaces() []string {
	sessions := []string{
		session("s1", "  Label one  "), session("s2", ""), session("s3", "three"), session("s4", "closed", "closed_at", "'2025'"),
		session("s5", "unplaced b"), session("s0", "unplaced a"), session("s6", "six"), session("s7", "seven"),
		"INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES (" + text("s\xff8") + ", " + text(" \xc2\xa0lab\xff\xfeel\xe2\x80 ") + ", '/d', 'a', 'b', 'c')",
		"INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES (" + text("z\xfe") + ", 'unplaced bytes', '/d', 'a', 'b', 'c')",
		"INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES (" + text("z\xc3\xa9") + ", 'unplaced accent', '/d', 'a', 'b', 'c')",
	}
	first := workspace("'w1'", "'First <&> é'", "'a'", "'p2'", quoted(layoutSplit("x", "vertical", layoutPane("p1"), layoutSplit("y", "horizontal", layoutPane("p2"), layoutTile("t1")))))
	first = append(first,
		legacyPaneRow("'w1'", "'p1'", "'s1'", "'row title'", "'2025-01'", "runtime_id", "'run-1'", "status", "'spawning'", "error", "'boom'"),
		legacyPaneRow("'w1'", "'p2'", "'s2'", "'  Row two\t'", "'2025-01'", "status", "'odd'"),
	)
	second := workspace("'w2'", "'Second'", "'b'", "'p1'", quoted(layoutSplit("x", "horizontal", layoutPane("p1"), layoutPane("p3"))))
	second = append(second,
		legacyPaneRow("'w2'", "'p1'", "'s3'", "''", "'2025-01'", "status", "'failed'"),
		legacyPaneRow("'w2'", "'p3'", "'s2'", "'newer place for s2'", "'2025-02'"),
	)
	dropped := workspace("'w3'", "'Dropped panes'", "'c'", "'gone'", quoted(layoutSplit("a", "vertical", layoutSplit("b", "vertical", layoutPane("no-row"), layoutPane("closed")), layoutSplit("c", "vertical", layoutPane("no-session"), layoutSplit("d", "vertical", layoutPane("missing"), layoutPane("null-session"))))))
	dropped = append(dropped,
		legacyPaneRow("'w3'", "'closed'", "'s4'", "'t'", "'1'"),
		legacyPaneRow("'w3'", "'no-session'", "''", "'t'", "'1'"),
		legacyPaneRow("'w3'", "'missing'", "'s-gone'", "'t'", "'1'"),
		legacyPaneRow("'w3'", "'null-session'", "NULL", "'t'", "'1'"),
	)
	documents := workspace("'w4'", "'Documents'", "'d'", "''", quoted(layoutSplit("a", "vertical", layoutTile("t9"), layoutPane("closed"))))
	documents = append(documents, legacyPaneRow("'w4'", "'closed'", "'s4'", "'t'", "'1'"))
	empty := workspace("'w5'", "''", "'e'", "''", "''")
	bare := []string{"INSERT INTO workspaces (id, title, directory, created_at, rank) VALUES ('w6', 'no layout', '/d', 'n', 'f')"}
	odd := workspace(text("w\xff7"), text("Odd\xff title\xe2\x80"), "'g'", text("p\xff"), text("{\"type\":\"split\",\"split_id\":\"s\",\"direction\":\"vertical\",\"ratio\":1e-7,\"ratio_locked\":true,\"unknown\":1,\"children\":[{\"type\":\"pane\",\"pane_id\":\"p1\",\"wanted_cols\":80},{\"type\":\"pane\",\"pane_id\":\"p\xc3\xa9\"}]}"))
	odd = append(odd,
		legacyPaneRow(text("w\xff7"), "'p1'", text("s\xff8"), text("pane\xff"), "'1'", "runtime_id", text("r\xff"), "error", text("e\xfe")),
		legacyPaneRow(text("w\xff7"), "'pé'", "'s7'", "'t'", "'1'"),
	)
	ties := workspace("'w8'", "'Ties'", "'h'", "'b'", quoted(layoutSplit("a", "vertical", layoutPane("a"), layoutPane("b"))))
	ties = append(ties,
		legacyPaneRow("'w8'", "'a'", "'s6'", "''", "'5'"),
		legacyPaneRow("'w8'", "'b'", "'s6'", "''", "'5'"),
	)
	return all(sessions, first, second, dropped, documents, empty, bare, odd, ties)
}

func manyWorkspaces(count int) []string {
	var made []string
	for i := range count {
		id := fmt.Sprintf("'w%02d'", i)
		made = append(made, session(fmt.Sprintf("s%02d", i), ""))
		made = append(made, workspace(id, id, fmt.Sprintf("'%02d'", count-i), "''", quoted(layoutPane("pane")))...)
		made = append(made, legacyPaneRow(id, "'pane'", fmt.Sprintf("'s%02d'", i), "'"+fmt.Sprint(i)+"'", "'u'"))
	}
	return made
}

func stampedRows() []string {
	return []string{
		"INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('r', 'o', '{}', 's', 'p', 's1', 'c', 'u')",
		"INSERT INTO chief_of_staff_dispatches (id, chief_session_id, session_id, workspace_id, brief, label, agent, directory, created_at, updated_at) VALUES ('d', 'c', 's', 'w', 'b', 'l', 'a', '/d', 'c', 'u')",
		"INSERT INTO workflow_runs (run_id, script_path, script_hash, status, created_at, updated_at) VALUES ('w', 'p', 'h', 's', 'c', 'u')",
		"INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at) VALUES ('def', 'n', 1, 1, '{}', 'c', 'u')",
	}
}

func single(layout string, rows ...string) []string {
	made := append([]string{session("s", "l"), session("s2", "m")}, workspace("'w'", "'Title \"q\"'", "'a'", "'p'", layout)...)
	return append(made, rows...)
}

func lateConversionScenarios() []scenario {
	onePane := legacyPaneRow("'w'", "'p'", "'s'", "'t'", "'u'")
	unconstrained := func(table, columns string) []string {
		return []string{"DROP TABLE " + table, "CREATE TABLE " + table + " (" + columns + ")"}
	}
	found := []scenario{
		late(159, "nothing to convert"),
		late(159, "rich workspaces", all(richWorkspaces(), stampedRows())...),
		late(159, "more workspaces than shortcuts", manyWorkspaces(12)...),
		late(159, "no workspace tables", "DROP TABLE workspace_layout_panes", session("s", "l"), session("c", "l", "closed_at", "'x'")),
		late(159, "shelf layout on", append(richWorkspaces(), "INSERT INTO settings (key, value) VALUES ('shelf_layout_enabled', ' TRUE ')")...),
		late(159, "shelf setting is null", append(single(quoted(layoutPane("p")), onePane), "INSERT INTO settings (key, value) VALUES ('shelf_layout_enabled', NULL)")...),
		late(159, "already converted", "INSERT INTO profile_migration (id, schema_version, phase) VALUES (1, 1, 'x')"),
		late(159, "profiles without a conversion", "INSERT INTO profiles (id, name, created_at) VALUES ('p', 'n', 'c')"),
		late(159, "layout is not json", single(quoted("{\"type\":"))...),
		late(159, "layout has trailing text", single(quoted("{} x"))...),
		late(159, "layout is a bare rune", single(text("\xff"))...),
		late(159, "layout ratio outside", single(quoted("{\"type\":\"split\",\"split_id\":\"a\",\"direction\":\"vertical\",\"ratio\":1,\"children\":[]}"))...),
		late(159, "layout direction unknown", single(quoted(layoutSplit("a", "diagonal", layoutPane("p"), layoutPane("q"))))...),
		late(159, "layout pane id padded", single(quoted(layoutPane(" p ")))...),
		late(159, "layout pane id twice", single(quoted(layoutSplit("a", "vertical", layoutPane("p"), layoutPane("p"))))...),
		late(159, "layout of unknown kind", single(quoted("{\"type\":\"wat\"}"))...),
		late(159, "layout empty object", single(quoted("{}"))...),
		late(159, "layout is null", single(quoted("null"))...),
		late(159, "layout keys repeated", single(quoted("{\"type\":\"split\",\"type\":\"pane\",\"pane_id\":\"x\",\"pane_id\":\"p\"}"), onePane)...),
		late(159, "layout keys in another case", single(quoted("{\"TYPE\":\"pane\",\"Pane_ID\":\"p\"}"), onePane)...),
		late(159, "layout field of the wrong type", single(quoted("{\"type\":\"pane\",\"Pane_ID\":5}"))...),
		late(159, "browser tabs and popped windows", single(quoted(layoutSplit("x", "vertical",
			"{\"type\":\"pane\",\"pane_id\":\"p\",\"window\":{\"x\":0.1,\"y\":-0.0,\"width\":1e21,\"height\":1e-7}}",
			layoutSplit("y", "horizontal",
				"{\"type\":\"tile\",\"tile_id\":\"b\",\"tile_kind\":\"browser\",\"tile_params\":\"http://a/?x=1&y=<2>\",\"tabs\":[{\"id\":\"1\",\"url\":\"http://a/?x=1&y=<2>\",\"pinned\":true},{\"id\":\"2\",\"url\":\"u\",\"title\":\"\\u2029\"}]}",
				"{\"type\":\"tile\",\"tile_id\":\"n\",\"tile_kind\":\"notebook\",\"show_requests\":2,\"accordion\":true}"))), legacyPaneRow("'w'", "'p'", "'s'", "''", "'u'"))...),
		late(159, "session id is blank", append(single(quoted(layoutPane("p")), legacyPaneRow("'w'", "'p'", "'  '", "'t'", "'u'")), session("  ", "blank"))...),
		late(159, "pane id used on another desktop", append(single(quoted(layoutPane("p")), onePane), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('p', 'elsewhere', 'agent', 'zz', 'c', 'u')")...),
		late(159, "session placed elsewhere", append(single(quoted(layoutPane("p")), onePane), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('other', 'elsewhere', 'agent', 's', 'c', 'u')")...),
		late(159, "workspace title is null", all(unconstrained("workspaces", "id TEXT, title TEXT, directory TEXT, created_at TEXT, rank TEXT"), []string{"INSERT INTO workspaces VALUES ('w', NULL, '/d', 'c', 'a')"})...),
		late(159, "workspaces without rank", unconstrained("workspaces", "id TEXT, title TEXT, directory TEXT, created_at TEXT")...),
		late(159, "layout column missing", unconstrained("workspace_layouts", "workspace_id TEXT, active_pane_id TEXT")...),
		late(159, "layout json is null", all(unconstrained("workspace_layouts", "workspace_id TEXT, active_pane_id TEXT, layout_json TEXT"), []string{"INSERT INTO workspace_layouts VALUES ('w', 'p', NULL)"})...),
		late(159, "pane title is null", all(unconstrained("workspace_layout_panes", "workspace_id TEXT, pane_id TEXT, session_id TEXT, runtime_id TEXT, title TEXT, status TEXT, error TEXT, updated_at TEXT"), []string{"INSERT INTO workspace_layout_panes VALUES ('w', 'p', 's', '', NULL, 'ready', '', 'u')"})...),
		late(159, "session label is a blob", append(single(quoted(layoutPane("p")), onePane), "UPDATE sessions SET label = X'206c20' WHERE id = 's'")...),
		late(159, "session closed_at is null", all(unconstrained("sessions", "id TEXT, label TEXT, closed_at TEXT, profile_id TEXT"), []string{"INSERT INTO sessions (id, label) VALUES ('s', 'l')"})...),
		late(159, "workspace ids are numbers", append([]string{session("7", "n")}, append(workspace("5", "6", "'a'", "'8'", quoted(layoutPane("8"))), legacyPaneRow("5", "8", "7", "9", "10"))...)...),
	}
	return found
}

func lateDesktopScenarios() []scenario {
	converted := func(name string, version int, rows []string, run ...string) scenario {
		return scenario{
			name:  fmt.Sprintf("late %d %s", version, name),
			setup: then(at(store.HomeDBFileName, 158), on(store.HomeDBFileName, rows...), at(store.HomeDBFileName, version-1), on(store.HomeDBFileName, run...)),
			mode:  fmt.Sprintf("to:%d", version),
		}
	}
	garden := all(
		collection(7, "core/garden", "seeds", "[{\"name\":\"title\",\"type\":\"string\"},{\"name\":\"rank\",\"type\":\"number\"},{\"name\":\"done\",\"type\":\"bool\"}]", "title"),
		collection(9, "core/garden", "review-runs", "[{\"name\":\"profile_id\",\"type\":\"string\"}]", "profile_id"),
		[]string{
			document(7, "s-000001", quoted("{\"title\":\"<a>\",\"n\":1.0}")), document(7, "s-000002", quoted("{\"profile_id\":\"old\"}")), document(9, "r", quoted("{}")),
			"INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('a', 'a', '{\"x\":1}', 's', 'p', 's', 'c', 'u'), ('b', 'b', '{\"profile_id\":\"kept\"}', 's', 'p', 's', 'c', 'u'), ('c', 'c', '{\"profile_id\":\"\"}', 's', 'p', 's', 'c', 'u'), ('d', 'd', '{\"profile_id\":null}', 's', 'p', 's', 'c', 'u')",
			"UPDATE delegation_operations SET profile_id = 'other' WHERE request_id = 'c'",
		},
	)
	placed := single(quoted(layoutPane("p")), legacyPaneRow("'w'", "'p'", "'s'", "'t'", "'u'"))
	set := func(columns string) string { return "UPDATE profile_migration SET " + columns }
	found := []scenario{
		converted("garden gets profiles", 165, nil, garden...),
		converted("garden gets profiles while placing", 165, placed, garden...),
		converted("no garden", 165, placed),
		converted("no conversion", 165, nil, "DELETE FROM profile_migration"),
		converted("phase is null", 165, nil, "DROP TABLE profile_migration", "CREATE TABLE profile_migration (id, schema_version, phase, revision, imported_groups, draft)", "INSERT INTO profile_migration VALUES (1, 159, NULL, 1, '', '')"),
		converted("schema version is text", 165, nil, set("schema_version = 'x'")),
		converted("revision is a real", 165, nil, set("revision = 1.5")),
		converted("manifest is blank", 165, nil, append(garden, set("imported_groups = '  '"))...),
		converted("manifest is damaged", 165, placed, set("imported_groups = '{\"profile_id\":'")),
		converted("draft is damaged", 165, placed, set("draft = '{'")),
		converted("draft is damaged but placed", 165, placed, append(garden, set("draft = '{', phase = 'complete'"))...),
		converted("desktop tree is damaged", 165, placed, "UPDATE desktops SET tree_json = '{\"type\"'"),
		converted("desktop focus is damaged", 165, placed, "UPDATE desktops SET focus_history = '[1]'"),
		converted("desktop focus is not json", 165, placed, "UPDATE desktops SET focus_history = ''"),
		converted("desktop revision is null", 165, placed, "DROP TABLE desktops", "CREATE TABLE desktops (id, profile_id, name, order_key, tree_json, active_pane_id, focus_history, revision)", "INSERT INTO desktops SELECT 'd', json_extract(imported_groups, '$.profile_id'), '', 'a', '', '', '[]', NULL FROM profile_migration"),
		converted("desktops without focus history", 165, placed, "ALTER TABLE desktops DROP COLUMN focus_history"),
		converted("document is damaged", 165, nil, append(collection(7, "core/garden", "seeds", "[]"), document(7, "s-000001", "'nope'"))...),
		converted("fields are damaged", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[{\"name\":', 'u')"),
		converted("fields are not a list", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '{}', 'u')"),
		converted("fields are null", 165, nil, append(collection(7, "core/garden", "seeds", "null"), document(7, "s-000001", "'{}'"))...),
		converted("field has another type", 165, nil, append(collection(7, "core/garden", "seeds", "[{\"name\":\"profile_id\",\"type\":\"number\"},null]", "profile_id"), document(7, "s-000001", "'{}'"))...),
		converted("field keys in another case", 165, nil, append(collection(7, "core/garden", "seeds", "[{\"NAME\":\"title\",\"Type\":\"string\",\"extra\":1}]"), document(7, "s-000001", "'{}'"))...),
		converted("field key in another case is a number", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[{\"NAME\":5}]', 'u')"),
		converted("field name is a number", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[{\"name\":5,\"type\":\"string\"}]', 'u')"),
		converted("field type is an object", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[null,{\"type\":{}}]', 'u')"),
		converted("field is a number", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[5]', 'u')"),
		converted("collection id is zero", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (0, 'core/garden', 'seeds', '[]', 'u')"),
		converted("focus history", 171, placed, "ALTER TABLE desktops DROP COLUMN focus_history"),
		converted("focus history already kept", 171, placed),
		{name: "late 99 to 171 in one upgrade", setup: then(at(store.HomeDBFileName, 98), on(store.HomeDBFileName,
			session("a", "a", "last_seen", "'2025-01-02T03:04:05+02:00'"),
			"INSERT INTO endpoints (id, name, ssh_target, profile, created_at, updated_at) VALUES ('e', 'n', 't', 'dev', 'c', 'u')",
		)), mode: "to:171"},
	}
	return found
}
