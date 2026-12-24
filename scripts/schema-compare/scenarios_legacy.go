package main

import (
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/store"
)

// through upgrades a database made at one version up to another, after the rows are in it.
func through(name string, from, to int, rows ...string) scenario {
	return scenario{
		name:  name,
		setup: then(at(store.HomeDBFileName, from), on(store.HomeDBFileName, rows...)),
		mode:  fmt.Sprintf("to:%d", to),
	}
}

func legacyScenarios() []scenario {
	return slices.Concat(
		[]scenario{
			through("everything from nothing", 0, 99),
			through("everything over the base rows", 0, 99, baseRows...),
			through("a session without an id", 0, 99, "INSERT INTO sessions (label, directory, state_since, state_updated_at, last_seen) VALUES ('l', '/d', '', '', '')"),
			through("an unversioned database with head_sha", 0, 99, append([]string{"ALTER TABLE prs ADD COLUMN head_sha TEXT"}, baseRows...)...),
		},
		pullRequestScenarios(), columnScenarios(), workspaceScenarios(), ticketScenarios(), automationScenarios(),
		documentScenarios(), stampScenarios(), notificationScenarios(), addedTableScenarios(), autoModeScenarios(),
		gardenScenarios(), mailboxScenarios(), automationIDScenarios(), sessionScenarios(), profileSchemaScenarios(),
		profileConversionScenarios(), desktopScenarios(),
	)
}

var baseRows = []string{
	`INSERT INTO sessions (id, label, directory, state, state_since, state_updated_at, last_seen) VALUES
		('s1', 'one', '/a', 'waiting_input', '2020-01-02T03:04:05Z', '2020-01-02T03:04:05Z', '2020-01-02T03:04:05Z'),
		('s2', 'two', '/b', 'idle', '2020-01-02T03:04:06+02:00', '2020-01-02T03:04:05Z', '2020-01-02T03:04:05Z'),
		('s3', x'ff00', '/c', 'unknown', '2020-01-02T03:04:07Z', '', '')`,
	`INSERT INTO prs (id, repo, number, title, url, role, state, last_updated, last_polled) VALUES
		('o/r#1', 'o/r', 1, 't', 'u', 'author', 'waiting', '', ''),
		('ghe:o/r#2', 'o/r', 2, 't', 'u', 'author', 'waiting', '', '')`,
	`INSERT INTO pr_interactions (pr_id, last_seen_sha) VALUES ('o/r#1', 'abc'), ('ghe:o/r#2', NULL)`,
	`INSERT INTO settings (key, value) VALUES ('review_loop_model', 'x'), ('ticketBoardScale', '1.5'), ('theme', x'fe')`,
	`INSERT INTO worktrees (path, branch, main_repo, created_at) VALUES ('/w', 'b', '/a', '2020-01-02T03:04:05Z')`,
	`INSERT INTO endpoints (id, name, ssh_target, created_at, updated_at) VALUES ('e1', 'n', 't', '2020-01-02T03:04:05+02:00', '2020-01-02T03:04:05Z')`,
}

func pullRequestScenarios() []scenario {
	pr := func(id string, number int) string {
		return fmt.Sprintf("INSERT INTO prs (id, repo, number, title, url, role, state, last_updated, last_polled) VALUES (%s, 'o/r', %d, 't', 'u', 'author', 'w', '', '')", id, number)
	}
	return []scenario{
		upgrading(20, "hosts and ids", pr("'o/r#1'", 1), pr("'ghe:o/r#2'", 2), pr("NULL", 3), pr("x'ff41'", 4), pr("''", 5), pr("7", 6),
			`INSERT INTO pr_interactions (pr_id) VALUES ('o/r#1'), ('ghe:o/r#2'), (NULL), ('')`),
		upgrading(20, "with a host already", "ALTER TABLE prs ADD COLUMN host TEXT NOT NULL DEFAULT 'x'", pr("'o/r#1'", 1)),
		upgrading(20, "an id that the prefix repeats", pr("'o/r#1'", 1), pr("'github.com:o/r#1'", 2)),
		upgrading(20, "an interaction that the prefix repeats", "INSERT INTO pr_interactions (pr_id) VALUES ('a'), ('github.com:a')"),
		upgrading(20, "two rows for one pull request", pr("'a'", 1), pr("'b'", 1)),
	}
}

func columnScenarios() []scenario {
	session := "INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES ('s', 'l', '/d', '', '', '')"
	added := func(version int, table, column string) []scenario {
		return []scenario{
			upgrading(version, "adds "+column),
			upgrading(version, "finds "+column+" there", "ALTER TABLE "+table+" ADD COLUMN "+column+" BLOB"),
		}
	}
	found := []scenario{
		upgrading(21, "keeps the sessions", session),
		upgrading(29, "without its table", "DROP TABLE review_loop_iterations"),
		upgrading(28, "without its table", "DROP TABLE review_loop_iterations"),
		upgrading(28, "adds result_text", "ALTER TABLE review_loop_iterations DROP COLUMN result_text"),
		upgrading(34, "adds the profile", "DROP TABLE endpoints",
			"CREATE TABLE endpoints (id TEXT PRIMARY KEY, name TEXT NOT NULL, ssh_target TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
			"INSERT INTO endpoints (id, name, ssh_target, created_at, updated_at) VALUES ('e', 'n', 't', '', '')"),
		upgrading(34, "finds the profile there"),
		upgrading(33, "drops the columns", "INSERT INTO review_comments (id, review_id, filepath, line_start, line_end, content, author, created_at, wont_fix, wont_fix_by) VALUES ('c', 'r', 'f', 1, 2, x'ff', 'a', '', 1, 'me')"),
		upgrading(33, "drops what is left of them", "ALTER TABLE review_comments DROP COLUMN wont_fix_by"),
		upgrading(33, "a column that an index holds", "CREATE INDEX held ON review_comments(wont_fix_by)"),
		upgrading(33, "without its table", "DROP TABLE review_comments"),
		upgrading(39, "adds the columns that are missing", "ALTER TABLE sessions ADD COLUMN agent_driver_run_id TEXT", session),
		upgrading(40, "adds the status and the error", "INSERT INTO workspace_layout_panes (workspace_id, pane_id, kind, title, created_at, updated_at) VALUES ('w', 'p', 'agent', 't', '', '')"),
		upgrading(40, "finds the status there", "ALTER TABLE workspace_layout_panes ADD COLUMN status TEXT"),
		upgrading(48, "drops the label", "INSERT INTO recent_locations (path, label, last_seen, use_count) VALUES ('/a', 'A', '2020-01-02T03:04:05Z', 3), (x'ff', x'fe', '', 'many')"),
		upgrading(48, "finds no label", "ALTER TABLE recent_locations DROP COLUMN label"),
		upgrading(48, "a label that an index holds", "CREATE INDEX held ON recent_locations(label)"),
		upgrading(92, "adds both pins", session),
		upgrading(92, "adds the parent", "ALTER TABLE sessions ADD COLUMN pinned_at TEXT", session),
		upgrading(97, "adds what is missing", "ALTER TABLE sessions ADD COLUMN activity_at TEXT", session),
		upgrading(93, "without its table", "DROP TABLE session_annotation_drafts"),
		upgrading(65, "without rounds", "DROP TABLE presentation_rounds"),
	}
	for _, c := range []struct {
		version       int
		table, column string
	}{
		{21, "sessions", "agent"}, {22, "sessions", "recoverable"}, {23, "sessions", "resume_session_id"},
		{29, "review_loop_iterations", "change_stats_json"}, {31, "sessions", "endpoint_id"},
		{38, "sessions", "agent_metadata"}, {57, "tickets", "resume_session_id"}, {60, "tickets", "reconciled_at"},
		{64, "sessions", "closed_intentionally_at"}, {65, "presentation_rounds", "verdict"}, {78, "sessions", "launch_intent"}, {85, "sessions", "turn_snoozed_until"},
		{93, "session_annotation_drafts", "note"}, {96, "sessions", "context_window_cap"},
	} {
		found = append(found, added(c.version, c.table, c.column)...)
	}
	return found
}

func workspaceScenarios() []scenario {
	session := func(id, workspace string) string {
		return fmt.Sprintf("INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen, workspace_id) VALUES (%s, 'label of ' || quote(%s), '/d', '', '', '', %s)", id, id, workspace)
	}
	pane := func(session, kind, title string) string {
		return fmt.Sprintf("INSERT INTO workspace_panes (session_id, pane_id, runtime_id, kind, title, created_at, updated_at) VALUES ('%s', 'main-%s', 'r', '%s', '%s', '2020-01-02T03:04:05Z', '2020-01-02T03:04:05Z')", session, kind, kind, title)
	}
	layouts := []string{
		session("'none'", "NULL"), session("'empty'", "''"), session("'w1a'", "'w1'"), session("'w1b'", "'w1'"),
		session("NULL", "NULL"), session("x'ff'", "NULL"), session("'blob'", "x'fe'"), session("'kept'", "'kept'"),
		"INSERT INTO workspaces (id, title, directory, created_at) VALUES ('kept', 'mine', '/k', '2020-01-02T03:04:05Z'), ('workspace-none', 'taken', '/t', '')",
		pane("none", "main", "Session"), pane("empty", "main", "Shell"), pane("w1a", "split", "Session"), pane("gone", "main", "Session"),
		"INSERT INTO session_workspaces (session_id, active_pane_id, layout_json, updated_at) VALUES ('none', 'main', '{}', '')",
		"INSERT INTO canvas_workspace_panels (workspace_id, panel_id, session_id, kind, title, world_x, world_y, width, height, created_at, updated_at) VALUES ('w1', 'p', 'w1a', 'k', 't', 1.5, 2, 3, 4, '', '')",
	}
	workspace := func(id, created string) string {
		return fmt.Sprintf("INSERT INTO workspaces (id, title, directory, created_at) VALUES (%s, 't', '/d', %s)", id, created)
	}
	many := "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 90) INSERT INTO workspaces (id, title, directory, created_at) SELECT printf('w%03d', i), 't', '/d', printf('2020-01-%02d', i % 7) FROM n"
	odd := []string{workspace("'b'", "'2020-01-02'"), workspace("'a'", "'2020-01-02'"), workspace("'z'", "'2019'"), workspace("x'ff'", "'2020'"), workspace("x'41'", "''"), workspace("5", "7"), workspace("''", "x'00'"), workspace("CAST(x'ff62' AS TEXT)", "'2021'")}
	muted := func(id, workspace, value string) string {
		return fmt.Sprintf("INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen, workspace_id, muted) VALUES ('%s', 'l', '/d', '', '', '', %s, %s)", id, workspace, value)
	}
	mutes := []string{
		"ALTER TABLE sessions ADD COLUMN muted INTEGER",
		workspace("'on'", "''"), workspace("'off'", "''"), workspace("'text'", "''"), workspace("'null'", "''"), workspace("''", "''"),
		muted("a", "'on'", "1"), muted("b", "'on'", "0"), muted("c", "'off'", "0"), muted("d", "'text'", "'1'"), muted("e", "'null'", "NULL"),
		muted("f", "''", "1"), muted("g", "NULL", "1"), muted("h", "'off'", "2"), muted("i", "'off'", "'yes'"),
	}
	backups := func(table string) []string {
		return []string{
			"CREATE TABLE IF NOT EXISTS " + table + " (workspace_id TEXT PRIMARY KEY, source_revision INTEGER NOT NULL, source_content TEXT NOT NULL, result_revision INTEGER NOT NULL, agent TEXT NOT NULL, model TEXT NOT NULL, created_at TEXT NOT NULL)",
			"INSERT INTO " + table + " (workspace_id, source_revision, source_content, result_revision, agent, model, created_at) VALUES ('" + table + "', 1, x'ff', 2, 'a', 'm', '')",
		}
	}
	contexts := "INSERT INTO workspace_contexts (workspace_id, content, revision, updated_by_session_id, updated_at) VALUES ('a', 'c', 1, 'attn-janitor', ''), ('b', 'c', 1, 'someone', ''), ('c', 'c', 1, x'6174746e2d6a616e69746f72', '')"
	return []scenario{
		upgrading(35, "makes workspaces", "INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES ('s', 'l', '/d', '', '', '')"),
		upgrading(35, "finds workspaces there", "CREATE TABLE workspaces (id TEXT PRIMARY KEY, extra BLOB)", "ALTER TABLE sessions ADD COLUMN workspace_id BLOB"),
		upgrading(37, "layouts", layouts...),
		upgrading(37, "nothing to lay out"),
		upgrading(37, "layout panes of another shape", append([]string{"CREATE TABLE workspace_layout_panes (workspace_id TEXT, pane_id TEXT, runtime_id TEXT)"}, layouts...)...),
		upgrading(37, "a pane without a title", session("'s'", "NULL"), "DROP TABLE workspace_panes",
			"CREATE TABLE workspace_panes (session_id TEXT, pane_id TEXT, kind TEXT, title TEXT, created_at TEXT, updated_at TEXT)",
			"INSERT INTO workspace_panes VALUES ('s', 'p', 'main', NULL, '', '')"),
		upgrading(41, "mutes move to workspaces", mutes...),
		upgrading(41, "nothing is muted", workspace("'w'", "''")),
		upgrading(41, "a mute that an index holds", append([]string{}, append(mutes, "CREATE INDEX held ON sessions(muted)")...)...),
		upgrading(45, "adds the column", "INSERT INTO chief_of_staff_dispatches (id, chief_session_id, session_id, workspace_id, brief, label, agent, directory, created_at, updated_at) VALUES ('d', 'c', 's', 'w', 'b', 'l', 'a', '/d', '', '')"),
		upgrading(45, "finds the column there", "ALTER TABLE chief_of_staff_dispatches ADD COLUMN structured_report_json BLOB"),
		upgrading(49, "ranks by age then id", odd...),
		upgrading(49, "ranks many", many),
		upgrading(49, "ranks only the unranked", "ALTER TABLE workspaces ADD COLUMN rank TEXT", workspace("'a'", "'1'"), workspace("'b'", "'2'"), workspace("'c'", "'3'"), "UPDATE workspaces SET rank = 'q' WHERE id = 'a'", "UPDATE workspaces SET rank = '' WHERE id = 'c'"),
		upgrading(49, "a workspace without an id", workspace("'a'", "'1'"), workspace("NULL", "'2'")),
		upgrading(50, "repairs ranks", append([]string{"UPDATE workspaces SET rank = ''"}, odd...)...),
		upgrading(50, "a workspace without an id", workspace("NULL", "'2'")),
		upgrading(52, "renames the backups", append(backups("workspace_context_janitor_backups"), contexts)...),
		upgrading(52, "keeps the new backups", append(append(backups("workspace_context_janitor_backups"), backups("workspace_keeper_compact_backups")...), contexts)...),
		upgrading(52, "finds no backups", "DROP TABLE workspace_context_janitor_backups", "DROP TABLE workspace_contexts"),
		upgrading(53, "adds closed_state"),
		upgrading(53, "without dispatches", "DROP TABLE chief_of_staff_dispatches"),
		upgrading(53, "finds closed_state there", "ALTER TABLE chief_of_staff_dispatches ADD COLUMN closed_state BLOB"),
		upgrading(54, "adds pinned", workspace("'w'", "''")),
		upgrading(54, "without workspaces", "DROP TABLE workspaces"),
		upgrading(54, "finds pinned there", "ALTER TABLE workspaces ADD COLUMN pinned BLOB"),
	}
}

func ticketScenarios() []scenario {
	ticket := func(id, assignee, status, archived string) string {
		return fmt.Sprintf("INSERT INTO tickets (id, title, status, assignee, created_at, updated_at, archived_at) VALUES ('%s', 't', '%s', '%s', '2020-01-02T03:04:05Z', '', '%s')", id, status, assignee, archived)
	}
	event := func(ticket, kind, author, created string) string {
		return fmt.Sprintf("INSERT INTO ticket_events (ticket_id, kind, author, created_at) VALUES ('%s', '%s', '%s', '%s')", ticket, kind, author, created)
	}
	owned := []string{
		ticket("open", "s", "todo", ""), ticket("done", "s", "done", ""), ticket("old", "s", "todo", "2020"), ticket("free", "", "todo", ""), ticket("assigned", "s", "todo", ""),
		event("open", "created", "c", "1"), event("done", "created", "c", "1"), event("old", "created", "c", "1"), event("free", "created", "c", "1"),
		event("assigned", "created", "c", "1"), event("assigned", "assigned", "c", "2"), event("open", "created", "c", "3"),
	}
	operation := "INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('r', 'o', '{}', 's', 'p', 'x', '', '')"
	roles := []string{
		"INSERT INTO ticket_role_owners (role, ticket_id, created_at) VALUES ('chief_of_staff', 'a', '1'), ('second', 'a', '1'), ('other', 'b', '9')",
		event("a", "created", "s1", "1"), event("a", "assigned", "s1", "2"), event("a", "status_changed", "s2", "1"), event("a", "commented", "s1", "1"),
		event("b", "created", "s3", "1"), event("a", "created", "", "1"),
		"INSERT INTO ticket_subscriptions (identity, ticket_id, created_at) VALUES ('s1', 'a', '1'), ('s1', 'b', '1'), ('s2', 'a', '2'), ('s3', 'b', '1')",
	}
	return []scenario{
		upgrading(59, "drops the review loops", "INSERT INTO settings (key, value) VALUES ('review_loop_model', 'a'), ('review_loop_last_prompt', NULL), ('kept', 'b')",
			"INSERT INTO review_loop_runs (id, source_session_id, repo_path, status, resolved_prompt, iteration_limit, created_at, updated_at) VALUES ('l', 's', '/r', 's', 'p', 1, '', '')"),
		upgrading(66, "owns the unassigned tickets", owned...),
		upgrading(66, "keeps the owners there", append(append([]string{}, owned...), "CREATE TABLE ticket_role_owners (role TEXT, ticket_id TEXT, created_at TEXT, PRIMARY KEY (role, ticket_id))", "INSERT INTO ticket_role_owners VALUES ('chief_of_staff', 'open', 'earlier')")...),
		upgrading(67, "renames handovers", event("a", "handover_submitted", "s", "1"), event("a", "handover", "s", "1"),
			"INSERT INTO ticket_activity (ticket_id, kind, created_at) VALUES ('a', 'handover', '1'), ('a', 'other', '1')"),
		upgrading(71, "adds the token", operation),
		upgrading(71, "without operations", "DROP TABLE delegation_operations"),
		upgrading(71, "finds the token there", "ALTER TABLE delegation_operations ADD COLUMN worktree_token BLOB", operation),
		upgrading(72, "adds the chief", operation),
		upgrading(72, "without operations", "DROP TABLE delegation_operations"),
		upgrading(72, "finds the chief there", "ALTER TABLE delegation_operations ADD COLUMN chief_session_id BLOB", operation),
		upgrading(99, "attributes to roles", roles...),
		upgrading(99, "finds author_role there", append([]string{"ALTER TABLE ticket_events ADD COLUMN author_role TEXT NOT NULL DEFAULT 'kept'"}, roles...)...),
		upgrading(99, "without events", "DROP TABLE ticket_events"),
	}
}

func automationScenarios() []scenario {
	rows := []string{
		"INSERT INTO tickets (id, title, status, created_at, updated_at) VALUES ('t', 't', 's', '', ''), ('u', 't', 's', '', '')",
		"UPDATE tickets SET automation_run_id = 'r' WHERE id = 't'",
		"INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at) VALUES ('d', 'n', 1, 1, '{}', '', '')",
		"INSERT INTO automation_occurrences (id, definition_id, provider, occurrence_key, observed_at, payload_json, created_at) VALUES ('o', 'd', 'p', 'k', '', '', '')",
		"INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, workspace_id, pane_id, created_at, updated_at) VALUES ('r', 'd', 'o', 1, '', '', 't', '', '', '', '', '')",
		"INSERT INTO automation_provider_cursors VALUES ('d', 'p', 's', '')",
		"INSERT INTO automation_ticket_occurrence_events VALUES ('r', 't', '')",
		"INSERT INTO automation_review_request_edges (definition_id, subject_key, host, last_observed_at, updated_at) VALUES ('d', 's', 'h', '', '')",
	}
	binding74 := "INSERT INTO automation_continuity_bindings (definition_id, continuity_key, ticket_id, session_id, workspace_id, pane_id, created_at, updated_at) VALUES ('d', 'k', 't', 's', 'w', 'p', '', '')"
	binding76 := binding74
	tickets := "INSERT INTO tickets (id, title, status, created_at, updated_at) VALUES ('t', 't', 's', '', ''), ('u', 't', 's', '', '')"
	return []scenario{
		upgrading(73, "makes the foundation", tickets),
		upgrading(73, "finds a foundation there", tickets, "DROP TABLE delegation_operations", "ALTER TABLE tickets ADD COLUMN automation_run_id TEXT", "UPDATE tickets SET automation_run_id = id"),
		upgrading(73, "finds definitions of another shape", "CREATE TABLE automation_definitions (id TEXT)", "CREATE TABLE automation_runs (id TEXT)"),
		upgrading(73, "runs that two tickets share", tickets, "ALTER TABLE tickets ADD COLUMN automation_run_id TEXT", "UPDATE tickets SET automation_run_id = 'r'"),
		upgrading(75, "adds the yaml", rows...),
		upgrading(75, "without definitions", "DROP TABLE automation_definitions"),
		upgrading(75, "finds the yaml there", "ALTER TABLE automation_definitions ADD COLUMN spec_yaml BLOB"),
		upgrading(76, "cleans the definitions", append(append([]string{}, rows...), binding74)...),
		upgrading(76, "without definitions", "DROP TABLE automation_definitions"),
		upgrading(76, "without the occurrence events", "DROP TABLE automation_ticket_occurrence_events"),
		upgrading(77, "states runs and bindings", append(append([]string{}, rows...), binding76)...),
		upgrading(77, "without runs", "DROP TABLE automation_runs"),
		upgrading(77, "without the cursors", "DROP TABLE automation_provider_cursors"),
		upgrading(79, "recoverable becomes a state", recoverableRows()...),
		upgrading(79, "without the flag", "ALTER TABLE sessions DROP COLUMN recoverable"),
		upgrading(79, "a flag that an index holds", append(recoverableRows(), "CREATE INDEX held ON sessions(recoverable)")...),
		upgrading(81, "opens the waiting turns", turnRows()...),
		upgrading(81, "finds the turns opened", append([]string{"ALTER TABLE sessions ADD COLUMN turn_opened_at TEXT NOT NULL DEFAULT ''"}, turnRows()...)...),
		upgrading(81, "finds the turns settled", append([]string{"ALTER TABLE sessions ADD COLUMN turn_settled_at TEXT NOT NULL DEFAULT 'kept'"}, turnRows()...)...),
	}
}

func recoverableRows() []string {
	var rows []string
	for i, value := range []string{"1", "0", "2", "'1'", "'yes'", "1.0"} {
		rows = append(rows, fmt.Sprintf("INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen, recoverable) VALUES ('s%d', 'l', '/d', '', '', '', %s)", i, value))
	}
	return rows
}

func turnRows() []string {
	var rows []string
	for i, state := range []string{"'waiting_input'", "'pending_approval'", "'unknown'", "'working'", "'idle'", "x'756e6b6e6f776e'"} {
		rows = append(rows, fmt.Sprintf("INSERT INTO sessions (id, label, directory, state, state_since, state_updated_at, last_seen) VALUES ('s%d', 'l', '/d', %s, 'since %d', '', '')", i, state, i))
	}
	return rows
}

func documentScenarios() []scenario {
	sql := func(text string) string { return "'" + strings.ReplaceAll(text, "'", "''") + "'" }
	declare := func(namespace, collection, fields string) string {
		return fmt.Sprintf("INSERT INTO document_collections (namespace, collection, fields_json, updated_at) VALUES (%s, %s, %s, '2020-01-02T03:04:05Z')", namespace, collection, fields)
	}
	store := func(namespace, collection, id, body string) string {
		return fmt.Sprintf("INSERT INTO documents (namespace, collection, id, body, created_at, updated_at) VALUES (%s, %s, %s, %s, '2020-01-02T03:04:05+02:00', '2020-01-02T03:04:%02dZ')", namespace, collection, id, sql(body), len(id))
	}
	fields := sql(`[{"name":"title","type":"string"},{"name":"n","type":"number"},{"name":"done","type":"bool"}]`)
	carried := []string{
		declare("'core/garden'", "'seeds'", fields),
		declare("'core/a'", "'empty'", "'[]'"),
		declare("'core/b'", "'null'", "'null'"),
		declare("'core/c'", "'loose'", sql(` [ ] `)),
		declare("'core/d'", "'blob'", "x'5b5d'"),
		declare("'core/e'", "'folded'", sql(`[{"NAME":"x","Type":"bool","other":{"a":[1]}},{"name":"y","type":"string","name":null},{"name":"z","type":"number","name":"w"}]`)),
		"INSERT INTO document_collections (namespace, collection, fields_json, updated_at) VALUES ('core/f', 'bytes', CAST(x'5b7b226e616d65223a2262222c2274797065223a22626f6f6c222c2278223a22ff227d5d' AS TEXT), CAST(x'ff' AS TEXT))",
		store("'core/garden'", "'seeds'", "'a'", `{"title":"t","n":1.5,"done":true}`),
		store("'core/garden'", "'seeds'", "'bb'", `{"title":7,"n":"x","extra":{"deep":[null]}}`),
		store("'core/garden'", "'seeds'", "'ccc'", `[1,2]`),
		store("'core/b'", "'null'", "'a'", `{}`),
		store("'core/z'", "'orphan'", "'dddd'", `{"a":1}`),
		store("'core/z'", "'orphan'", "'e'", `"text"`),
		store("'not checked'", "'Orphan'", "'f'", `{}`),
	}
	carried[3] = declare("'core/c'", "'loose'", "' [ ] '")
	orphanless := carried[:len(carried)-1]
	refused := func(name string, rows ...string) scenario {
		return upgrading(89, name, rows...)
	}
	declared := func(name, fields string) scenario {
		return refused("a declaration "+name, declare("'core/a'", "'ok'", "'[]'"), declare("'core/b'", "'bad'", sql(fields)))
	}
	found := []scenario{
		upgrading(89, "carries the collections", orphanless...),
		upgrading(89, "an orphan with a bad address", carried...),
		upgrading(89, "an empty store"),
		upgrading(89, "carried already", "DROP TABLE document_collections", "CREATE TABLE document_collections (id INTEGER, namespace TEXT)"),
		upgrading(89, "without the documents", "DROP TABLE documents"),
		upgrading(89, "without the collections", "DROP TABLE document_collections"),
		refused("a namespace without an owner", declare("'garden'", "'a'", "'[]'")),
		refused("an empty namespace", declare("''", "'a'", "'[]'")),
		refused("a collection in capitals", declare("'core/a'", "'A b'", "'[]'")),
		refused("an empty collection", declare("'core/a'", "''", "'[]'")),
		refused("a namespace that is a blob", declare("x'636f72652f61'", "'a'", "'[]'"), store("x'636f72652f61'", "'a'", "'1'", "{}")),
		refused("one address as text and blob", declare("'core/a'", "'a'", "'[]'"), declare("x'636f72652f61'", "'a'", "'[]'")),
		refused("a body that is not JSON", declare("'core/a'", "'a'", sql(`[{"name":"t","type":"string"}]`)), store("'core/a'", "'a'", "'1'", "{")),
		refused("orphans that are not JSON", store("'core/a'", "'a'", "'1'", "{")),
		refused("a documents table with a null", "DROP TABLE documents", "CREATE TABLE documents (namespace TEXT, collection TEXT, id TEXT, body TEXT, created_at TEXT, updated_at TEXT)",
			"INSERT INTO documents VALUES ('core/a', 'a', '1', '{}', '', NULL)"),
		refused("a declaration that is null", "DROP TABLE document_collections", "CREATE TABLE document_collections (namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)",
			"INSERT INTO document_collections VALUES ('core/a', 'a', NULL, '')"),
		refused("a namespace that is null", "DROP TABLE document_collections", "CREATE TABLE document_collections (namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)",
			"INSERT INTO document_collections VALUES (NULL, 'a', '[]', '')"),
		refused("a declaration with invalid bytes", declare("'core/a'", "'a'", "CAST(x'5b7b226e616d65223a2261ff222c2274797065223a22626f6f6c227d5d' AS TEXT)")),
	}
	for _, c := range [][2]string{
		{"that is empty", ``}, {"that stops", `[{"name":"a"`}, {"that is an object", `{"name":"a"}`}, {"that is a number", `1e999`},
		{"that is text", `"a"`}, {"of numbers", `[1]`}, {"of a list", `[null,[]]`}, {"with a numbered name", `[{"NaMe":1,"type":true}]`},
		{"with an object for a type", `[{"name":"a","type":{}}]`}, {"with a trailing comma", `[{"name":"a",}]`}, {"with a second value", `[] []`},
		{"with a bad escape", "[\"\\q\"]"}, {"with a control character", "[\"\x01\"]"}, {"with a half literal", `[tru]`}, {"with a bad number", `[1.]`},
		{"with a field without a name", `[{"type":"bool"}]`}, {"with a reserved name", `[{"name":"created_at","type":"string"}]`},
		{"with a name of two words", `[{"name":"a b","type":"string"}]`}, {"with a name twice", `[{"name":"a","type":"string"},{"name":"a","type":"bool"}]`},
		{"with an unknown type", `[{"name":"a","type":"date"}]`}, {"with no type", `[{"name":"a"}]`},
		{"with names that differ in case", `[{"name":"a","type":"string"},{"name":"A","type":"string"}]`},
	} {
		found = append(found, declared(c[0], c[1]))
	}

	revisionless := func(id string) []string {
		return []string{
			"INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (" + id + ", 'core/a', 'c" + id + "', '[]', '')",
			"CREATE TABLE doc_" + id + " (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID",
			"INSERT INTO doc_" + id + " VALUES ('x', '{}', '', '')",
		}
	}
	return append(found,
		upgrading(90, "numbers the old documents", append(revisionless("3"), revisionless("12")...)...),
		upgrading(90, "finds revisions there", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/a', 'a', '[]', '')",
			"CREATE TABLE doc_1 (id TEXT PRIMARY KEY, rev TEXT)", "INSERT INTO doc_1 VALUES ('x', 'kept')"),
		upgrading(90, "a collection without its table", append(revisionless("1"), "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (2, 'core/a', 'gone', '[]', '')")...),
	)
}

var legacyEarlyOddStamps = []string{
	"'2020-01-02T03:04:05Z'", "'2020-01-02T03:04:05+02:00'", "'2020-01-02T03:04:05.5-07:30'", "'2020-01-02T03:04:05.000000000Z'",
	"'2020-01-02T3:04:05Z'", "'2020-01-02T03:04:05,25Z'", "'2020-01-02T03:04:05.1234567899999Z'", "'2020-01-02T03:04:05+24:00'",
	"'0000-01-01T00:00:00+01:00'", "'9999-12-31T23:00:00-05:00'", "''", "'soon'", "'2020-01-02 03:04:05'", "'2020-02-30T00:00:00Z'",
	"'2020-01-02t03:04:05z'", "'2020-01-02T03é04:05Z'", "17", "2.5", "x'323032302d30312d30325430333a30343a30355a'", "x'ff'",
	"CAST(x'ff' AS TEXT)",
}

func stampScenarios() []scenario {
	var documents, jobs, notifications, sessions, cursors, edges, operations, endpoints, workspaces, panes, runs []string
	documents = []string{
		"CREATE TABLE doc_1 (id TEXT PRIMARY KEY, body TEXT, rev INTEGER, created_at TEXT, updated_at TEXT)",
		"CREATE TABLE doc_2 (id TEXT PRIMARY KEY, body TEXT, rev INTEGER, created_at TEXT, updated_at TEXT) WITHOUT ROWID",
		"INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/a', 'a', '[]', '2020-01-02T03:04:05+01:00'), (2, 'core/a', 'b', '[]', 'never')",
		"INSERT INTO doc_2 VALUES ('k', '{}', 1, '2020-01-02T03:04:05+01:00', '2020-01-02T03:04:05+01:00')",
	}
	for i, stamp := range legacyEarlyOddStamps {
		other := legacyEarlyOddStamps[(i+1)%len(legacyEarlyOddStamps)]
		documents = append(documents, fmt.Sprintf("INSERT INTO doc_1 VALUES (%d, '{}', 1, %s, %s)", i, stamp, other))
		jobs = append(jobs, fmt.Sprintf("INSERT INTO jobs (id, kind, state, scheduled_at, created_at, updated_at) VALUES ('j%d', 'k', 's', %s, %s, %s)", i, stamp, other, stamp))
		notifications = append(notifications, fmt.Sprintf("INSERT INTO notifications (id, kind, created_at, read_at) VALUES ('n%d', 'k', %s, %s)", i, stamp, other))
		sessions = append(sessions, fmt.Sprintf("INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen, turn_opened_at, turn_settled_at, turn_snoozed_until) VALUES ('s%d', 'l', '/d', '', '', '', %s, %s, %s)", i, stamp, other, stamp))
		cursors = append(cursors, fmt.Sprintf("INSERT INTO automation_provider_cursors VALUES ('d%d', 'p', 's', %s)", i, stamp))
		edges = append(edges, fmt.Sprintf("INSERT INTO automation_review_request_edges (definition_id, subject_key, host, last_observed_at, updated_at) VALUES ('d', 's%d', 'h', %s, %s)", i, stamp, other))
		operations = append(operations, fmt.Sprintf("INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('r%d', 'o%d', '{}', 's', 'p', 'x', %s, %s)", i, i, stamp, other))
		endpoints = append(endpoints, fmt.Sprintf("INSERT INTO endpoints (id, name, ssh_target, created_at, updated_at) VALUES ('e%d', 'n', 't', %s, %s)", i, stamp, other))
		workspaces = append(workspaces, fmt.Sprintf("INSERT INTO workspaces (id, title, directory, created_at) VALUES ('w%d', 't', '/d', %s)", i, stamp))
		panes = append(panes, fmt.Sprintf("INSERT INTO workspace_layout_panes (workspace_id, pane_id, kind, title, created_at, updated_at) VALUES ('w', 'p%d', 'k', 't', %s, %s)", i, stamp, other))
		runs = append(runs, fmt.Sprintf("INSERT INTO workflow_runs (run_id, script_path, script_hash, status, created_at, updated_at) VALUES ('r%d', 'p', 'h', 's', %s, %s)", i, stamp, other))
	}
	when := "'2020-01-02T03:04:05+02:00'"
	job := func(id string) string {
		return fmt.Sprintf("INSERT INTO jobs (id, kind, unique_key, state, scheduled_at, created_at, updated_at) VALUES (%s, 'k', '', 's', %s, %s, %s)", id, when, when, when)
	}
	turns := slices.Concat(sessions, cursors, edges, operations, endpoints, workspaces, panes, runs)
	loose := func(table, columns string) []string {
		return []string{"DROP TABLE " + table, "CREATE TABLE " + table + " (" + columns + ")"}
	}
	return []scenario{
		upgrading(91, "restamps the documents", documents...),
		upgrading(91, "nothing to restamp"),
		upgrading(91, "a collection without its table", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (5, 'core/a', 'a', '[]', '')"),
		upgrading(91, "a document without a stamp", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/a', 'a', '[]', '')",
			"CREATE TABLE doc_1 (id TEXT, created_at TEXT, updated_at TEXT)", "INSERT INTO doc_1 VALUES ('a', '2020-01-02T03:04:05+02:00', '')", "INSERT INTO doc_1 VALUES ('b', '', NULL)"),
		upgrading(94, "restamps jobs and notifications", append(slices.Concat(jobs, notifications), job("NULL"), job("x'ff'"))...),
		upgrading(94, "a job without a stamp", append(loose("jobs", "id TEXT, scheduled_at TEXT, created_at TEXT, updated_at TEXT"), "INSERT INTO jobs VALUES ('a', '', NULL, '')")...),
		upgrading(94, "a notification without a stamp", append(append(loose("notifications", "id TEXT, created_at TEXT, read_at TEXT"), job("'a'")), "INSERT INTO notifications VALUES ('a', '', NULL)")...),
		upgrading(94, "without notifications", "DROP TABLE notifications"),
		upgrading(95, "restamps turns, cursors and listings", turns...),
		upgrading(95, "skips the tables it lacks", append(append([]string{}, sessions...), "DROP TABLE automation_provider_cursors", "DROP TABLE workspaces", "DROP TABLE workflow_runs")...),
		upgrading(95, "a turn table of another shape", loose("delegation_operations", "request_id TEXT")...),
		upgrading(95, "a workspace without a stamp", append(loose("workspaces", "id TEXT, created_at TEXT"), "INSERT INTO workspaces VALUES ('a', NULL)")...),
		upgrading(95, "keys of every type", append(loose("workspaces", "id, created_at TEXT"), "INSERT INTO workspaces VALUES (NULL, "+when+"), (1, "+when+"), (2.5, "+when+"), (x'', "+when+"), (x'ff', "+when+"), (CAST(x'ff' AS TEXT), "+when+"), ('a', "+when+")")...),
	}
}

func session(id, label string, rest ...string) string {
	columns, values := "id, label, directory, state_since, state_updated_at, last_seen", literal(id)+", "+literal(label)+", '/tmp', '2025-01-02T03:04:05Z', '2025-02-03T04:05:06Z', '2025-03-04T05:06:07Z'"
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

func notificationScenarios() []scenario {
	rows := []string{
		"INSERT INTO tickets (id, title, status, assignee, created_at, updated_at) VALUES ('t1', 'one', 'open', 'sess-a', 'T1', 'T1')",
		"INSERT INTO ticket_role_owners (role, ticket_id, created_at) VALUES ('chief', 't1', 'T1'), ('other', 't1', 'T2'), ('', 't1', 'T3')",
		"INSERT INTO ticket_events (ticket_id, kind, author, created_at) VALUES ('t1', 'created', 'sess-a', 'T1'), ('t1', 'assigned', 'sess-b', 'T2'), ('t1', 'commented', 'sess-c', 'T1'), ('t1', 'status_changed', 'sess-d', 'T3'), ('t1', 'created', 'sess-e', 'T9')",
		"INSERT INTO ticket_subscriptions (identity, ticket_id, created_at) VALUES ('sess-a', 't1', 'T1'), ('sess-b', 't1', 'T7'), ('sess-d', 't1', 'T3'), ('sess-e', 't1', 'T9')",
	}
	return []scenario{
		upgrading(99, "role-acted events", rows...),
		upgrading(99, "role column already there", append([]string{"ALTER TABLE ticket_events ADD COLUMN author_role TEXT NOT NULL DEFAULT ''"}, rows...)...),
		upgrading(99, "no role owners table", "DROP TABLE ticket_role_owners"),
		upgrading(100, "severity", "INSERT INTO notifications (id, kind, created_at) VALUES ('n1', 'k', 'now')"),
		upgrading(100, "severity already there", "ALTER TABLE notifications ADD COLUMN severity TEXT"),
		upgrading(101, "dispatch messages dropped", "PRAGMA foreign_keys = OFF", "INSERT INTO chief_of_staff_dispatch_messages (id, dispatch_id, sender_session_id, target_session_id, content, created_at) VALUES ('m', 'd', 's', 't', 'c', 'now')"),
		upgrading(104, "parks"),
	}
}

func addedTableScenarios() []scenario {
	ticketAttention := "INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES ('s', 'l', '/d', 'a', 'b', 'c')"
	return []scenario{
		upgrading(106, "session cost column", ticketAttention),
		upgrading(106, "session cost column already there", "ALTER TABLE sessions ADD COLUMN session_cost_json BLOB"),
		upgrading(107, "delivery seq"),
		upgrading(107, "delivery seq already there", "ALTER TABLE ticket_delivery_attention ADD COLUMN delivered_through_seq TEXT"),
		upgrading(107, "delivery table missing", "DROP TABLE ticket_delivery_attention"),
		upgrading(109, "auto mode tables"),
		upgrading(110, "denial rule", "INSERT INTO automode_denials (created_at) VALUES ('now')"),
		upgrading(111, "one pending ask", "INSERT INTO automode_proposals (kind, value, proposed_by, created_at, state) VALUES ('rule', 'v', 'a', 'now', 'pending'), ('rule', 'v', 'a', 'now', 'discarded')"),
		upgrading(111, "duplicate pending ask", "INSERT INTO automode_proposals (kind, value, proposed_by, created_at) VALUES ('rule', 'v', 'a', 'now'), ('rule', 'v', 'a', 'now')"),
		upgrading(114, "single models", "INSERT INTO automode_config (id, classifier_model, escalation_model) VALUES (1, 'a \"b\" <c>', '')"),
		upgrading(114, "lists already there", "ALTER TABLE automode_config ADD COLUMN classifier_models TEXT NOT NULL DEFAULT '[]'", "ALTER TABLE automode_config ADD COLUMN escalation_models TEXT", "INSERT INTO automode_config (id, classifier_model, escalation_model, classifier_models, escalation_models) VALUES (1, 'x', 'y', '[\"kept\"]', '')"),
		upgrading(114, "single already gone", "ALTER TABLE automode_config DROP COLUMN classifier_model", "INSERT INTO automode_config (id, escalation_model) VALUES (1, "+bytesText("bad\xffname")+")"),
		upgrading(117, "provenance indexes"),
		upgrading(118, "font scale moves", "INSERT INTO settings (key, value) VALUES ('ticketBoardScale', '1.25')"),
		upgrading(118, "font scale kept", "INSERT INTO settings (key, value) VALUES ('ticketBoardScale', '1.25'), ('gardenScale', NULL)"),
		upgrading(119, "baseline cycle"),
		upgrading(120, "watches"),
		upgrading(121, "model request stamps", session("a", "a"), session("b", "b")),
		upgrading(121, "model request stamps already there", "ALTER TABLE sessions ADD COLUMN last_model_request_at TEXT", session("a", "a", "last_model_request_at", "NULL"), session("b", "b", "last_model_request_at", "''"), session("c", "c", "last_model_request_at", "'kept'")),
		upgrading(122, "recovery journal"),
		upgrading(123, "transcript path", session("a", "a")),
		upgrading(127, "pull requests"),
		upgrading(128, "status cursor"),
		upgrading(129, "exit screens"),
		upgrading(130, "tombstones", session("a", "a", "closed_intentionally_at", "'then'"), session("b", "b")),
		upgrading(131, "driver columns", "ALTER TABLE sessions DROP COLUMN agent_driver_run_id", session("a", "a")),
		upgrading(133, "unread index"),
		upgrading(134, "workspace context removed",
			"INSERT INTO settings (key, value) VALUES ('workspace_keeper_compact', '1'), ('notebook.cron.timezone', 'x'), ('kept', 'y')",
			"INSERT INTO jobs (id, kind, state, scheduled_at, created_at, updated_at) VALUES ('j1', 'compact_context', 's', 'n', 'n', 'n'), ('j2', 'kept', 's', 'n', 'n', 'n')",
			"INSERT INTO tasks (id, kind, subject, state, next_attempt_at, created_at, updated_at) VALUES ('t1', 'notebook_cron', 'x', 's', 'n', 'n', 'n'), ('t2', 'kept', 'x', 's', 'n', 'n', 'n')"),
		upgrading(135, "closed columns", session("a", "a")),
		upgrading(135, "one closed column there", "ALTER TABLE sessions ADD COLUMN closed_by TEXT", session("a", "a", "closed_by", "NULL")),
		upgrading(136, "worktree state", "INSERT INTO worktrees (path, branch, main_repo, created_at) VALUES ('/p', 'b', '/m', 'now')"),
		upgrading(136, "worktree column there", "ALTER TABLE worktrees ADD COLUMN dirty TEXT"),
		upgrading(137, "repository", session("a", "a", "main_repo", "'/repo'"), session("b", "b"), session("c", "c", "main_repo", bytesText("/r\xffp"))),
		upgrading(137, "repository already there", "ALTER TABLE sessions ADD COLUMN repository TEXT NOT NULL DEFAULT ''", session("a", "a", "main_repo", "'/repo'")),
		upgrading(138, "delegation preferences"),
		upgrading(141, "driver transcript", session("a", "a")),
		upgrading(142, "recovery facts", "ALTER TABLE delegation_operations ADD COLUMN branch TEXT"),
		upgrading(143, "handover"),
		upgrading(144, "parents"),
		upgrading(146, "guardian", "INSERT INTO automode_config (id) VALUES (1)"),
		upgrading(147, "diagnostics", "INSERT INTO notifications (id, kind, created_at) VALUES ('n1', 'k', 'now')"),
		upgrading(148, "seed events",
			"INSERT INTO agent_mailbox_items (id, recipient_session_id, kind, created_at, coalesce_key) VALUES ('a', 'r', 'garden_seed', 'n', '1'), ('b', 'r', 'peer_message', 'n', '2')",
			"INSERT INTO agent_mailbox_items (id, recipient_session_id, kind, created_at, notified_at, read_at, coalesce_key) VALUES ('c', 'r', 'garden_seed', 'n', 'n', 'n', '3')"),
		upgrading(149, "delegation index"),
		upgrading(150, "readiness"),
		upgrading(151, "instances", "INSERT INTO endpoints (id, name, ssh_target, profile, created_at, updated_at) VALUES ('e', 'n', 't', 'dev', 'c', 'u')", "INSERT INTO profile_roles (role, session_id) VALUES ('chief_of_staff', 's')"),
		upgrading(151, "instances already named", "CREATE TABLE instance_roles (role TEXT)", "ALTER TABLE endpoints ADD COLUMN instance TEXT"),
		upgrading(154, "launch stamps", session("a", "a", "state", "'launching'"), session("b", "b"), session("c", "c", "state", "'launching'", "closed_at", "'x'")),
		upgrading(156, "todos dropped", session("a", "a", "todos", "'[]'")),
		upgrading(156, "todos gone", "ALTER TABLE sessions DROP COLUMN todos"),
	}
}

func autoModeScenarios() []scenario {
	promoted := "INSERT INTO automode_proposals (kind, value, state, created_at) VALUES ('model', 'm', 'promoted', 'now')"
	lists := func(classifier, escalation string) string {
		return "INSERT INTO automode_config (id, classifier_models, escalation_models) VALUES (1, " + classifier + ", " + escalation + ")"
	}
	found := []scenario{
		upgrading(124, "no config row", promoted),
		upgrading(124, "promoted models", promoted, lists(literal("[\" a \",\"b\",\"a\",\"\",null,\"<c>&\",\"\\n\"]"), literal("[\"b\",\"d é\"]"))),
		upgrading(124, "models never promoted", lists(literal("[\"a\"]"), literal("not json"))),
		upgrading(124, "models already set", "ALTER TABLE automode_config ADD COLUMN models TEXT NOT NULL DEFAULT '[]'", promoted, lists(literal("[\"a\"]"), "''"), "UPDATE automode_config SET models = '[\"mine\"]'"),
		upgrading(124, "models empty string", "ALTER TABLE automode_config ADD COLUMN models TEXT NOT NULL DEFAULT '[]'", promoted, lists(literal("[\"a\"]"), "'null'"), "UPDATE automode_config SET models = ''"),
		upgrading(124, "no models chosen", promoted, lists("'[]'", "''")),
		upgrading(124, "one list missing", "ALTER TABLE automode_config DROP COLUMN escalation_models"),
		upgrading(124, "one list missing with a row", promoted, "ALTER TABLE automode_config DROP COLUMN escalation_models", "INSERT INTO automode_config (id) VALUES (1)"),
		upgrading(124, "list is a number", promoted, lists("5", "''")),
		upgrading(124, "list is a blob", promoted, lists("X'5b2261225d'", "''")),
		upgrading(124, "list column null", "ALTER TABLE automode_config DROP COLUMN classifier_models", "ALTER TABLE automode_config ADD COLUMN classifier_models TEXT", "INSERT INTO automode_config (id) VALUES (1)"),
	}
	for name, broken := range map[string]string{
		"truncated": "[\"a\"", "trailing comma": "[\"a\",]", "trailing text": "[] x", "object": "{}", "string": "\"a\"", "number element": "[\"a\",1]", "object element": "[{}]",
		"bad literal": "[tru]", "bad number": "[01]", "bare minus": "[-]", "dot": "[1.]", "bad escape": "[\"\\x\"]", "short unicode": "[\"\\u12\"]", "unicode not hex": "[\"\\u12zz\"]",
		"control character": "[\"a\tb\"]", "not utf8 outside": "[\xff]", "quote outside": "['a']", "only space": "  ", "missing colon": "{\"a\" 1}", "missing name": "{1:2}", "after member": "{\"a\":1 2}",
		"after element": "[1 2]", "open string": "[\"ab", "cut rune": "[\"\xe2\x80", "rune outside": "é", "escape not utf8": "[\"\\\xff\"]", "object in object": "{\"a\":{\"b\":}}",
	} {
		found = append(found, upgrading(124, "list "+name, promoted, lists(bytesText(broken), "''")))
	}
	for _, depth := range []int{10000, 10001} {
		nested := strings.Repeat("[", depth) + strings.Repeat("]", depth)
		found = append(found, upgrading(124, fmt.Sprintf("list nested %d deep", depth), promoted, lists(literal(nested), "''")))
	}
	environment := func(value string) string {
		return "INSERT INTO automode_config (id, environment) VALUES (1, " + value + ")"
	}
	found = append(found,
		upgrading(125, "no row"),
		upgrading(125, "notes", environment(literal("[\"one\",\"  \",\"\",null,\"two <a> & b\",\"  padded  \",\"\\u2028 \\ud800 é\"]"))),
		upgrading(125, "note not utf8", environment(bytesText("[\"a\xff\xfeb\"]"))),
		upgrading(125, "empty", environment("'  '")),
		upgrading(125, "null list", environment("'null'")),
		upgrading(125, "not a list", environment("'{}'")),
		upgrading(125, "number line", environment("'[\"a\",2]'")),
		upgrading(125, "not json", environment("'nope'")),
		upgrading(125, "environment is a number", environment("7")),
		upgrading(125, "no environment column", "ALTER TABLE automode_config DROP COLUMN environment"),
	)
	globs := func(allow, deny string, rest ...string) []string {
		return append([]string{"INSERT INTO automode_config (id, allow_patterns, hard_deny) VALUES (1, " + literal(allow) + ", " + literal(deny) + ")"}, rest...)
	}
	proposals := "INSERT INTO automode_proposals (kind, value, state, created_at) VALUES ('model', 'm', 'pending', 'n'), ('rule', 'r', 'pending', 'n'), ('host', 'h', 'pending', 'n'), ('allow', 'a', 'pending', 'n'), ('allow', 'b', 'promoted', 'n')"
	found = append(found,
		upgrading(140, "globs", globs("[\"git status\",\"git log *\",\"*\",\"\",\"rm -rf *.tmp\",\"a?b\",\"  spaced   out  \",\"attn automode env\",\"attn automode policy *\",\"attn automode host list\",null,\"<x> & y\"]",
			"[\"sudo *\",\"attn automode rule remove\",\"dd if=*\",\"curl é\"]", proposals)...),
		upgrading(140, "only shipped globs", globs("[\"attn automode env\"]", "[]")...),
		upgrading(140, "no globs", globs("", "null", proposals)...),
		upgrading(140, "rules already set", globs("[\"ls\"]", "[]", "ALTER TABLE automode_config ADD COLUMN rules TEXT NOT NULL DEFAULT '[]'", "UPDATE automode_config SET rules = ' [{}] '")...),
		upgrading(140, "rules blank", globs("[\"ls\"]", "[]", "ALTER TABLE automode_config ADD COLUMN rules TEXT NOT NULL DEFAULT '[]'", "UPDATE automode_config SET rules = '   '")...),
		upgrading(140, "allow is not a list", globs("{}", "[]")...),
		upgrading(140, "deny is damaged", globs("[\"ls\"]", "[\"a\"")...),
		upgrading(140, "one glob column", "ALTER TABLE automode_config DROP COLUMN allow_patterns"),
		upgrading(140, "no glob columns", "ALTER TABLE automode_config DROP COLUMN allow_patterns", "ALTER TABLE automode_config DROP COLUMN hard_deny", proposals),
		upgrading(140, "no config row", proposals),
		upgrading(140, "no config table", "DROP TABLE automode_config"),
	)
	return found
}

func gardenScenarios() []scenario {
	seeds := declared(7, "core/garden", "seeds", "[{\"name\":\"title\",\"type\":\"string\"}]", "")
	seeded := func(bodies ...string) []string {
		made := append([]string{}, seeds...)
		for i, body := range bodies {
			made = append(made, document(7, fmt.Sprintf("s-%06d", i), body))
		}
		return made
	}
	long := strings.Repeat("abcdefghij", 6) + " " + strings.Repeat("k", 39) + " tail"
	found := []scenario{
		upgrading(126, "no seeds collection"),
		upgrading(126, "slugs", seeded(
			literal("{\"title\":\"The fix of the thing in a very long list of many words here\",\"step_slug\":\"the-fix-of\"}"),
			literal("{ \"title\" : \"Fix it\" , \"step_slug\" : \"stale\", \"n\": 1.50e+00, \"html\":\"<a>&\", \"esc\":\"\\u0041\\/\", \"z\": { \"b\" : [ 1 , 2 ] , \"b\": -0.0 }, \"A\":true}"),
			literal("{\"title\":\"Fix it\"}"),
			literal("{\"title\":\"of the and\",\"step_slug\":7}"),
			literal("{\"title\":5,\"step_slug\":null}"),
			literal("{\"Title\":\"Upper key\",\"title\":null}"),
			literal("{\"title\":\"first\",\"title\":\"Second Wins\",\"é\":\"\\u2028\",\"< k >\":1}"),
			literal("{\"title\":\"Éclair ÄÖ 東京 İstanbul\"}"),
			literal("{\"title\":"+"\""+long+"\"}"),
			literal("{}"),
			literal("[1]"),
			literal("not json"),
			literal("\"text\""),
			literal("{\"title\":\"kept\",\"step_slug\":\"kept\"}"),
			bytesText("{\"title\":\"bad\xffname\",\"raw\":\"\xfe\",\"k\xff\":1,\"line\":\"\xe2\x80\xa8\"}"),
		)...),
		upgrading(126, "body null", append(seeded(), "CREATE TABLE doc_copy (id TEXT, body TEXT, rev INTEGER, updated_at TEXT)", "DROP TABLE doc_7", "ALTER TABLE doc_copy RENAME TO doc_7", "INSERT INTO doc_7 VALUES ('a', NULL, 1, 'u')")...),
		upgrading(126, "no seed table", "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[]', 'u')"),
		upgrading(126, "collection id is text", "DROP TABLE document_collections", "CREATE TABLE document_collections (id, namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)", "INSERT INTO document_collections (id, namespace, collection) VALUES ('seven', 'core/garden', 'seeds')"),
	}
	dispatches := declared(8, "core/garden", "dispatches", "[]", "")
	watching := func(bodies ...string) []string {
		made := slices.Concat(seeds, dispatches, []string{document(7, "s-planted", literal("{}"))})
		for i, body := range bodies {
			made = append(made, document(8, fmt.Sprintf("d%d", i), body))
		}
		return made
	}
	found = append(found,
		upgrading(139, "no garden"),
		upgrading(139, "no seeds", dispatches...),
		upgrading(139, "watches", append(watching(
			literal("{\"dispatcher_session\":\"w1\",\"crown\":\"s-planted\"}"),
			literal("{\"dispatcher_session\":\"w1\",\"crown\":\"s-planted\",\"extra\":1}"),
			literal("{\"dispatcher_session\":\"w2\",\"crown\":\"s-missing\"}"),
			literal("{\"dispatcher_session\":\"w3\",\"crown\":\"s-planted\",\"from_chief\":true,\"agent\":null}"),
			literal("{\"session_id\":\"s\",\"dispatcher_session\":\"w4 <é>\",\"crown\":\"s-planted\"}"),
			literal("{\"dispatcher_session\":\"\",\"crown\":\"s-planted\"}"),
			literal("{\"crown\":\"s-planted\"}"),
			literal("null"),
		), "INSERT INTO garden_seed_watches VALUES ('w1', 's-planted', 'before')")...),
		upgrading(139, "unreadable dispatch", watching(literal("{\"dispatcher_session\":\"w1\",\"crown\":\"s-planted\"}"), literal("{"))...),
		upgrading(139, "empty dispatch", watching("''")...),
	)
	return found
}

func mailboxScenarios() []scenario {
	messages := []string{
		"INSERT INTO agent_messages (id, sender_session_id, target_session_id, content, created_at, delivered_at) VALUES ('m1', 'a', 'b', 'hello', '1', ''), ('m2', 'a', 'b', 'bell', '2', '3'), ('m3', '', 'b', 'upkeep', '4', '5'), ('m4', 'a', 'c', " + bytesText("x\xff") + ", '6', '')",
		"INSERT INTO garden_seed_bells (watcher_session_id, seed_id, event_kind, message_id, created_at) VALUES ('b', 's-1', 'wilted', 'm2', '2'), ('b', 's-2', 'k', 'gone', '2')",
	}
	return []scenario{
		upgrading(132, "messages split", messages...),
		upgrading(132, "already migrated", "DROP TABLE agent_messages", "CREATE TABLE agent_mailbox_items (id TEXT)"),
		upgrading(132, "neither table", "DROP TABLE agent_messages"),
		upgrading(132, "no bells table", "DROP TABLE garden_seed_bells"),
		upgrading(168, "inbox",
			"INSERT INTO agent_mailbox_items (id, recipient_session_id, kind, created_at, notified_at, read_at, coalesce_key, prompt) VALUES ('a', 'r', 'k', '1', '', '', '', 'p'), ('b', 'r', 'k', '2', '3', '', 'key', ''), ('c', 'r', 'k', '3', '4', '5', 'key', ''), ('d', 'q', 'k', '4', '2', '', '', '')",
			"INSERT INTO pull_request_watches (session_id, pr_id, mode, created_at) VALUES ('s', 'p', 'm', 'c')",
			"INSERT INTO presentations (id, session_id, title, kind, repo_path, created_at) VALUES ('p', 's', 't', 'k', '/r', 'c')",
			"INSERT INTO jobs (id, kind, state, scheduled_at, created_at, updated_at) VALUES ('j1', 'reconcile', 's', 'n', 'n', 'n'), ('j2', 'kept', 's', 'n', 'n', 'n')"),
		upgrading(168, "inbox table there", "CREATE TABLE inbox_items (id TEXT)"),
	}
}

func automationIDScenarios() []scenario {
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
	dispatches := declared(8, "core/garden", "dispatches", "[]", "")
	seeds := declared(7, "core/garden", "seeds", "[]", "")
	crowned := []string{document(8, "sess-crowned", literal("{\"crown\":\"s-crown1\"}")), document(8, "sess-z", literal("{}"))}
	found := []scenario{
		upgrading(145, "no garden", rows...),
		upgrading(145, "crowned runs", slices.Concat(dispatches, seeds, crowned, rows)...),
		upgrading(145, "no rows"),
		upgrading(145, "no runs table", "DROP TABLE automation_runs"),
		upgrading(145, "binding without a ticket id", "ALTER TABLE automation_continuity_bindings DROP COLUMN ticket_id"),
		upgrading(145, "binding id is null", definition("def-a", "1", "'{}'"), "DROP TABLE automation_continuity_bindings", "CREATE TABLE automation_continuity_bindings (id TEXT, definition_id TEXT, continuity_key TEXT, ticket_id TEXT, session_id TEXT, workspace_id TEXT, pane_id TEXT, status TEXT DEFAULT 'active', created_at TEXT, updated_at TEXT)", "INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, created_at) VALUES (NULL, 'def-a', 'k', 't', 's', 'c')"),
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
		upgrading(159, "automations take numbers", converted...),
		upgrading(159, "automation spec is not json", definition("def-a", "1", "'nope'")),
		upgrading(159, "automation table missing", "DROP TABLE automation_provider_cursors"),
	)
	return found
}

func sessionScenarios() []scenario {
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
		add(model, literal(long(model)))
	}
	add("padded-model", literal(long(" gpt-5.5 ")))
	add("short", literal(state("gpt-5.5", usage(272000, ""), "\"agent|gpt-5.5\":"+usage(272000, ""), "")))
	add("exact-move", literal(state("gpt-5.5", usage(272001, ""), "\"agent|gpt-5.5\":"+usage(272001, ""), "")))
	add("more-than-there", literal(state("gpt-5.5", usage(300000, ""), "\"agent|gpt-5.5\":"+usage(1, ""), "")))
	add("onto-tier", literal(state("gpt-5.5", usage(300000, ",\"reported_cost_usd\":0.1"), "\"agent|gpt-5.5\":"+usage(900000, ",\"reported_cost_usd\":1.5e-7")+",\"agent|gpt-5.5|long-context\":"+usage(5, ",\"reported_cost_usd\":2e21"), "")))
	add("fast", literal("{\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"observations\":{\"a\":{\"model\":\"gpt-5.5\",\"purpose\":\" guardian \",\"fast_mode\":true,\"usage\":"+usage(1, "")+"},\"b\":{\"model\":\"gpt-5.5\",\"fast_mode\":true,\"usage\":"+usage(2, "")+"}}}"))
	add("odd-keys", literal("{\"ledger\":{\"gpt-5.5\":"+usage(600000, "")+",\" agent | gpt-5.5 \":"+usage(400000, "")+",\"|x|fast|long-context\":{},\"a|b|c\":null},\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("every-field", literal("{\"Initialized\":true,\"CURSOR\":\"x\",\"usage_unavailable\":true,\"measurement_incomplete\":true,\"sources\":{\"b\":{\"cursor\":\"2\"},\"a\":{},\"a\":{\"cursor\":\"\"},\"n\":null},\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"observations\":{\"z\":{\"MODEL\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+",\"usage\":{\"output_tokens\":1}},\"n\":null},\"finalized\":[\"one\",null,\"<two>\"],\"unknown\":{\"deep\":[1,2,3]},\"cursor\":null}"))
	add("repeated-fields", literal("{\"ledger\":{\"agent|a\":"+usage(1, "")+"},\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}},\"observations\":{\"p\":{\"model\":\"none\"}},\"finalized\":[\"a\",\"b\"],\"finalized\":[null]}"))
	add("ledger-null", literal("{\"ledger\":{\"agent|gpt-5.5\":"+usage(600000, "")+"},\"ledger\":null,\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("no-ledger", literal("{\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("empty-ledger", literal("{\"ledger\":{},\"observations\":{\"o\":{\"model\":\"gpt-5.5\",\"usage\":"+usage(300000, "")+"}}}"))
	add("not-utf8", bytesText(state("gpt-5.5", usage(300000, ""), "\"agent|gpt-5.5\":"+usage(600000, ""), ",\"o\xff2\":{\"observation_id\":\"\xfe\",\"model\":\"m\",\"usage\":{}}")))
	for id, broken := range map[string]string{
		"blank": "  ", "null": "null", "array": "[]", "truncated": "{\"ledger\":", "wrong-type": "{\"initialized\":1}", "fraction": "{\"ledger\":{\"agent|gpt-5.5\":{\"input_tokens\":1.0}}}",
		"exponent": "{\"ledger\":{\"a|b\":{\"input_tokens\":1e3}}}", "too-big": "{\"ledger\":{\"a|b\":{\"input_tokens\":9223372036854775808}}}", "infinite": "{\"ledger\":{\"a|b\":{\"reported_cost_usd\":1e999}}}",
		"observation-array": "{\"observations\":[]}", "sources-string": "{\"sources\":\"x\"}",
	} {
		add(broken, literal(broken))
		cost[len(cost)-1] = session(id, id, "session_cost_json", literal(broken))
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
		seen = append(seen, session(fmt.Sprintf("s%02d", i), "l", "last_seen", literal(stamp)))
	}
	found := []scenario{
		upgrading(152, "long-context costs", cost...),
		upgrading(163, "sol costs", cost...),
		upgrading(152, "cost column is null", "ALTER TABLE sessions DROP COLUMN session_cost_json", "ALTER TABLE sessions ADD COLUMN session_cost_json TEXT", session("a", "a", "session_cost_json", "X'00'")),
		upgrading(153, "preferences carried", preferences(literal("{\"revision\":7,\"roles\":[]}"))),
		upgrading(153, "preferences without a revision", preferences("'{}'")),
		upgrading(153, "preferences revision below one", preferences("'{\"revision\":-3}'")),
		upgrading(153, "preferences revision is text", preferences("'{\"revision\":\"abc\"}'")),
		upgrading(153, "preferences are not json", preferences(bytesText("no\xffpe"))),
		upgrading(153, "no preferences row"),
		upgrading(153, "no preferences table", "DROP TABLE delegation_preferences"),
		upgrading(155, "stamps to UTC", seen...),
		upgrading(155, "stamp is a number", session("a", "a", "last_seen", "5")),
		upgrading(155, "session id is null", "DROP TABLE sessions", "CREATE TABLE sessions (id TEXT, last_seen TEXT)", "INSERT INTO sessions VALUES (NULL, '2025-01-02T03:04:05+01:00')"),
	}
	apps := slices.Concat(
		declared(3, "app/one", "things", "[{\"name\":\"a\",\"type\":\"string\"}]", "", "a"),
		declared(4, "core/garden", "seeds", "[]", ""),
		[]string{
			"INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (5, 'app/two', 'gone', '[]', 'u'), (6, 'App/upper', 'x', '[]', 'u')",
			"INSERT INTO bus_consumers (name) VALUES ('app:one'), ('App:two'), ('kept')",
			"INSERT INTO supervised_parks (child, parked_at) VALUES ('runtime', 'n'), ('other', 'n')",
			"INSERT INTO notifications (id, kind, source_kind, created_at) VALUES ('a', 'k', 'app', 'n'), ('b', 'k', 'app_runtime', 'n'), ('c', 'k', 'other', 'n')",
		},
	)
	found = append(found,
		upgrading(157, "apps retired", apps...),
		upgrading(157, "collection id is text", "DROP TABLE document_collections", "CREATE TABLE document_collections (id, namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)", "INSERT INTO document_collections (id, namespace) VALUES ('x', 'app/a')"),
		upgrading(157, "collection id is null", "DROP TABLE document_collections", "CREATE TABLE document_collections (id, namespace TEXT, collection TEXT, fields_json TEXT, updated_at TEXT)", "INSERT INTO document_collections (id, namespace) VALUES (NULL, 'app/a')"),
	)
	return found
}

func profileSchemaScenarios() []scenario {
	chief := func(rest ...string) []string {
		return append([]string{
			"UPDATE sessions SET profile_id = 'p1' WHERE 0",
			"INSERT INTO profiles (id, name, created_at) VALUES ('p1', 'one', 'n'), ('p2', 'two', 'n')",
		}, rest...)
	}
	kept := "INSERT INTO kept_conversations (resume_id, agent, source_path, bytes, stored_bytes, copied_at, deleted_at) VALUES ('a', 'c', '/a', 1, 1, 'n', ''), ('b', 'c', '/b', 1, 1, 'n', 'gone')"
	return []scenario{
		upgrading(158, "profile tables", session("a", "a")),
		upgrading(158, "profile column there", "ALTER TABLE sessions ADD COLUMN profile_id TEXT", session("a", "a")),
		upgrading(160, "crew profiles"),
		upgrading(161, "chief of one profile", chief(session("s", "s", "profile_id", "'p2'"), "INSERT INTO instance_roles (role, session_id) VALUES ('chief_of_staff', 's')")...),
		upgrading(161, "chief without a profile", chief(session("s", "s"), "INSERT INTO instance_roles (role, session_id) VALUES ('chief_of_staff', 's')")...),
		upgrading(161, "no roles table", "DROP TABLE instance_roles"),
		upgrading(162, "workspace tables dropped", session("a", "a", "workspace_id", "'w'")),
		upgrading(162, "indexed column stays", "CREATE INDEX extra ON delegation_operations(workspace_id)"),
		upgrading(164, "kept conversations"),
		upgrading(166, "pins", kept),
		upgrading(166, "deleted by there", "ALTER TABLE kept_conversations ADD COLUMN deleted_by TEXT NOT NULL DEFAULT ''", kept, "UPDATE kept_conversations SET deleted_by = 'person' WHERE resume_id = 'b'"),
		upgrading(167, "launch desktops", session("a", "a"), session("b", "b"), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('pane', 'desk', 'agent', 'a', 'c', 'u')"),
		upgrading(167, "launch columns there", "ALTER TABLE sessions ADD COLUMN last_desktop_id TEXT NOT NULL DEFAULT 'kept'", "ALTER TABLE desktops ADD COLUMN empty_since TEXT", session("a", "a")),
		upgrading(169, "successors", session("a", "a")),
		upgrading(170, "several tiles", session("a", "a"), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at, runtime_id) VALUES ('pane', 'desk', 'agent', 'a', 'c', 'u', 'r')"),
		upgrading(170, "several tiles without runtimes", "ALTER TABLE desktop_panes DROP COLUMN runtime_id"),
	}
}

func layoutTile(id string) string {
	return "{\"type\":\"tile\",\"tile_id\":\"" + id + "\",\"tile_kind\":\"markdown\",\"tile_params\":\"/tmp/<a>&.md\"}"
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
		"INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES (" + bytesText("s\xff8") + ", " + bytesText(" \xc2\xa0lab\xff\xfeel\xe2\x80 ") + ", '/d', 'a', 'b', 'c')",
		"INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES (" + bytesText("z\xfe") + ", 'unplaced bytes', '/d', 'a', 'b', 'c')",
		"INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES (" + bytesText("z\xc3\xa9") + ", 'unplaced accent', '/d', 'a', 'b', 'c')",
	}
	first := workspace("'w1'", "'First <&> é'", "'a'", "'p2'", literal(split("x", "vertical", "0.3333333333333333", pane("p1"), split("y", "horizontal", "0.3333333333333333", pane("p2"), layoutTile("t1")))))
	first = append(first,
		legacyPaneRow("'w1'", "'p1'", "'s1'", "'row title'", "'2025-01'", "runtime_id", "'run-1'", "status", "'spawning'", "error", "'boom'"),
		legacyPaneRow("'w1'", "'p2'", "'s2'", "'  Row two\t'", "'2025-01'", "status", "'odd'"),
	)
	second := workspace("'w2'", "'Second'", "'b'", "'p1'", literal(split("x", "horizontal", "0.3333333333333333", pane("p1"), pane("p3"))))
	second = append(second,
		legacyPaneRow("'w2'", "'p1'", "'s3'", "''", "'2025-01'", "status", "'failed'"),
		legacyPaneRow("'w2'", "'p3'", "'s2'", "'newer place for s2'", "'2025-02'"),
	)
	dropped := workspace("'w3'", "'Dropped panes'", "'c'", "'gone'", literal(split("a", "vertical", "0.3333333333333333", split("b", "vertical", "0.3333333333333333", pane("no-row"), pane("closed")), split("c", "vertical", "0.3333333333333333", pane("no-session"), split("d", "vertical", "0.3333333333333333", pane("missing"), pane("null-session"))))))
	dropped = append(dropped,
		legacyPaneRow("'w3'", "'closed'", "'s4'", "'t'", "'1'"),
		legacyPaneRow("'w3'", "'no-session'", "''", "'t'", "'1'"),
		legacyPaneRow("'w3'", "'missing'", "'s-gone'", "'t'", "'1'"),
		legacyPaneRow("'w3'", "'null-session'", "NULL", "'t'", "'1'"),
	)
	documents := workspace("'w4'", "'Documents'", "'d'", "''", literal(split("a", "vertical", "0.3333333333333333", layoutTile("t9"), pane("closed"))))
	documents = append(documents, legacyPaneRow("'w4'", "'closed'", "'s4'", "'t'", "'1'"))
	empty := workspace("'w5'", "''", "'e'", "''", "''")
	bare := []string{"INSERT INTO workspaces (id, title, directory, created_at, rank) VALUES ('w6', 'no layout', '/d', 'n', 'f')"}
	odd := workspace(bytesText("w\xff7"), bytesText("Odd\xff title\xe2\x80"), "'g'", bytesText("p\xff"), bytesText("{\"type\":\"split\",\"split_id\":\"s\",\"direction\":\"vertical\",\"ratio\":1e-7,\"ratio_locked\":true,\"unknown\":1,\"children\":[{\"type\":\"pane\",\"pane_id\":\"p1\",\"wanted_cols\":80},{\"type\":\"pane\",\"pane_id\":\"p\xc3\xa9\"}]}"))
	odd = append(odd,
		legacyPaneRow(bytesText("w\xff7"), "'p1'", bytesText("s\xff8"), bytesText("pane\xff"), "'1'", "runtime_id", bytesText("r\xff"), "error", bytesText("e\xfe")),
		legacyPaneRow(bytesText("w\xff7"), "'pé'", "'s7'", "'t'", "'1'"),
	)
	ties := workspace("'w8'", "'Ties'", "'h'", "'b'", literal(split("a", "vertical", "0.3333333333333333", pane("a"), pane("b"))))
	ties = append(ties,
		legacyPaneRow("'w8'", "'a'", "'s6'", "''", "'5'"),
		legacyPaneRow("'w8'", "'b'", "'s6'", "''", "'5'"),
	)
	return slices.Concat(sessions, first, second, dropped, documents, empty, bare, odd, ties)
}

func manyWorkspaces(count int) []string {
	var made []string
	for i := range count {
		id := fmt.Sprintf("'w%02d'", i)
		made = append(made, session(fmt.Sprintf("s%02d", i), ""))
		made = append(made, workspace(id, id, fmt.Sprintf("'%02d'", count-i), "''", literal(pane("pane")))...)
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

func profileConversionScenarios() []scenario {
	onePane := legacyPaneRow("'w'", "'p'", "'s'", "'t'", "'u'")
	unconstrained := func(table, columns string) []string {
		return []string{"DROP TABLE " + table, "CREATE TABLE " + table + " (" + columns + ")"}
	}
	found := []scenario{
		upgrading(159, "nothing to convert"),
		upgrading(159, "rich workspaces", slices.Concat(richWorkspaces(), stampedRows())...),
		upgrading(159, "more workspaces than shortcuts", manyWorkspaces(12)...),
		upgrading(159, "no workspace tables", "DROP TABLE workspace_layout_panes", session("s", "l"), session("c", "l", "closed_at", "'x'")),
		upgrading(159, "shelf layout on", append(richWorkspaces(), "INSERT INTO settings (key, value) VALUES ('shelf_layout_enabled', ' TRUE ')")...),
		upgrading(159, "shelf setting is null", append(single(literal(pane("p")), onePane), "INSERT INTO settings (key, value) VALUES ('shelf_layout_enabled', NULL)")...),
		upgrading(159, "already converted", "INSERT INTO profile_migration (id, schema_version, phase) VALUES (1, 1, 'x')"),
		upgrading(159, "profiles without a conversion", "INSERT INTO profiles (id, name, created_at) VALUES ('p', 'n', 'c')"),
		upgrading(159, "layout is not json", single(literal("{\"type\":"))...),
		upgrading(159, "layout has trailing text", single(literal("{} x"))...),
		upgrading(159, "layout is a bare rune", single(bytesText("\xff"))...),
		upgrading(159, "layout ratio outside", single(literal("{\"type\":\"split\",\"split_id\":\"a\",\"direction\":\"vertical\",\"ratio\":1,\"children\":[]}"))...),
		upgrading(159, "layout direction unknown", single(literal(split("a", "diagonal", "0.3333333333333333", pane("p"), pane("q"))))...),
		upgrading(159, "layout pane id padded", single(literal(pane(" p ")))...),
		upgrading(159, "layout pane id twice", single(literal(split("a", "vertical", "0.3333333333333333", pane("p"), pane("p"))))...),
		upgrading(159, "layout of unknown kind", single(literal("{\"type\":\"wat\"}"))...),
		upgrading(159, "layout empty object", single(literal("{}"))...),
		upgrading(159, "layout is null", single(literal("null"))...),
		upgrading(159, "layout keys repeated", single(literal("{\"type\":\"split\",\"type\":\"pane\",\"pane_id\":\"x\",\"pane_id\":\"p\"}"), onePane)...),
		upgrading(159, "layout keys in another case", single(literal("{\"TYPE\":\"pane\",\"Pane_ID\":\"p\"}"), onePane)...),
		upgrading(159, "layout field of the wrong type", single(literal("{\"type\":\"pane\",\"Pane_ID\":5}"))...),
		upgrading(159, "browser tabs and popped windows", single(literal(split("x", "vertical",
			"0.3333333333333333",
			"{\"type\":\"pane\",\"pane_id\":\"p\",\"window\":{\"x\":0.1,\"y\":-0.0,\"width\":1e21,\"height\":1e-7}}",
			split("y", "horizontal",
				"0.3333333333333333",
				"{\"type\":\"tile\",\"tile_id\":\"b\",\"tile_kind\":\"browser\",\"tile_params\":\"http://a/?x=1&y=<2>\",\"tabs\":[{\"id\":\"1\",\"url\":\"http://a/?x=1&y=<2>\",\"pinned\":true},{\"id\":\"2\",\"url\":\"u\",\"title\":\"\\u2029\"}]}",
				"{\"type\":\"tile\",\"tile_id\":\"n\",\"tile_kind\":\"notebook\",\"show_requests\":2,\"accordion\":true}"))), legacyPaneRow("'w'", "'p'", "'s'", "''", "'u'"))...),
		upgrading(159, "session id is blank", append(single(literal(pane("p")), legacyPaneRow("'w'", "'p'", "'  '", "'t'", "'u'")), session("  ", "blank"))...),
		upgrading(159, "pane id used on another desktop", append(single(literal(pane("p")), onePane), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('p', 'elsewhere', 'agent', 'zz', 'c', 'u')")...),
		upgrading(159, "session placed elsewhere", append(single(literal(pane("p")), onePane), "INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('other', 'elsewhere', 'agent', 's', 'c', 'u')")...),
		upgrading(159, "workspace title is null", slices.Concat(unconstrained("workspaces", "id TEXT, title TEXT, directory TEXT, created_at TEXT, rank TEXT"), []string{"INSERT INTO workspaces VALUES ('w', NULL, '/d', 'c', 'a')"})...),
		upgrading(159, "workspaces without rank", unconstrained("workspaces", "id TEXT, title TEXT, directory TEXT, created_at TEXT")...),
		upgrading(159, "layout column missing", unconstrained("workspace_layouts", "workspace_id TEXT, active_pane_id TEXT")...),
		upgrading(159, "layout json is null", slices.Concat(unconstrained("workspace_layouts", "workspace_id TEXT, active_pane_id TEXT, layout_json TEXT"), []string{"INSERT INTO workspace_layouts VALUES ('w', 'p', NULL)"})...),
		upgrading(159, "pane title is null", slices.Concat(unconstrained("workspace_layout_panes", "workspace_id TEXT, pane_id TEXT, session_id TEXT, runtime_id TEXT, title TEXT, status TEXT, error TEXT, updated_at TEXT"), []string{"INSERT INTO workspace_layout_panes VALUES ('w', 'p', 's', '', NULL, 'ready', '', 'u')"})...),
		upgrading(159, "session label is a blob", append(single(literal(pane("p")), onePane), "UPDATE sessions SET label = X'206c20' WHERE id = 's'")...),
		upgrading(159, "session closed_at is null", slices.Concat(unconstrained("sessions", "id TEXT, label TEXT, closed_at TEXT, profile_id TEXT"), []string{"INSERT INTO sessions (id, label) VALUES ('s', 'l')"})...),
		upgrading(159, "workspace ids are numbers", append([]string{session("7", "n")}, append(workspace("5", "6", "'a'", "'8'", literal(pane("8"))), legacyPaneRow("5", "8", "7", "9", "10"))...)...),
	}
	return found
}

func desktopScenarios() []scenario {
	converted := func(name string, version int, rows []string, run ...string) scenario {
		return scenario{
			name:  fmt.Sprintf("%d %s", version, name),
			setup: then(at(store.HomeDBFileName, 158), on(store.HomeDBFileName, rows...), at(store.HomeDBFileName, version-1), on(store.HomeDBFileName, run...)),
			mode:  fmt.Sprintf("to:%d", version),
		}
	}
	garden := slices.Concat(
		declared(7, "core/garden", "seeds", "[{\"name\":\"title\",\"type\":\"string\"},{\"name\":\"rank\",\"type\":\"number\"},{\"name\":\"done\",\"type\":\"bool\"}]", "", "title"),
		declared(9, "core/garden", "review-runs", "[{\"name\":\"profile_id\",\"type\":\"string\"}]", "", "profile_id"),
		[]string{
			document(7, "s-000001", literal("{\"title\":\"<a>\",\"n\":1.0}")), document(7, "s-000002", literal("{\"profile_id\":\"old\"}")), document(9, "r", literal("{}")),
			"INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('a', 'a', '{\"x\":1}', 's', 'p', 's', 'c', 'u'), ('b', 'b', '{\"profile_id\":\"kept\"}', 's', 'p', 's', 'c', 'u'), ('c', 'c', '{\"profile_id\":\"\"}', 's', 'p', 's', 'c', 'u'), ('d', 'd', '{\"profile_id\":null}', 's', 'p', 's', 'c', 'u')",
			"UPDATE delegation_operations SET profile_id = 'other' WHERE request_id = 'c'",
		},
	)
	placed := single(literal(pane("p")), legacyPaneRow("'w'", "'p'", "'s'", "'t'", "'u'"))
	set := func(columns string) string { return "UPDATE profile_migration SET " + columns }
	found := []scenario{
		converted("garden gets profiles", 165, nil, garden...),
		converted("garden gets profiles while placing", 165, placed, garden...),
		converted("no garden", 165, placed),
		converted("no conversion", 165, nil, "DELETE FROM profile_migration"),
		converted("phase is null", 165, nil, "DROP TABLE profile_migration", "CREATE TABLE profile_migration (id, schema_version, phase, revision, imported_groups, draft)", "INSERT INTO profile_migration VALUES (1, 159, NULL, 1, '', '')"),
		converted("schema version is text", 165, nil, set("schema_version = 'x'")),
		converted("revision is a real", 165, nil, set("revision = 1.5")),
		converted("manifest is blank", 165, nil, slices.Concat(garden, []string{set("imported_groups = '  '")})...),
		converted("draft is damaged, nothing placed", 165, nil, slices.Concat(garden, []string{set("draft = '{', phase = 'complete'")})...),
		converted("manifest is damaged", 165, placed, set("imported_groups = '{\"profile_id\":'")),
		converted("draft is damaged", 165, placed, set("draft = '{'")),
		converted("draft is damaged but placed", 165, placed, slices.Concat(garden, []string{set("draft = '{', phase = 'complete'")})...),
		converted("desktop tree is damaged", 165, placed, "UPDATE desktops SET tree_json = '{\"type\"'"),
		converted("desktop focus is damaged", 165, placed, "UPDATE desktops SET focus_history = '[1]'"),
		converted("desktop focus is not json", 165, placed, "UPDATE desktops SET focus_history = ''"),
		converted("desktop revision is null", 165, placed, "DROP TABLE desktops", "CREATE TABLE desktops (id, profile_id, name, order_key, tree_json, active_pane_id, focus_history, revision)", "INSERT INTO desktops SELECT 'd', json_extract(imported_groups, '$.profile_id'), '', 'a', '', '', '[]', NULL FROM profile_migration"),
		converted("desktops without focus history", 165, placed, "ALTER TABLE desktops DROP COLUMN focus_history"),
		converted("document is damaged", 165, nil, append(declared(7, "core/garden", "seeds", "[]", ""), document(7, "s-000001", "'nope'"))...),
		converted("fields are damaged", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[{\"name\":', 'u')"),
		converted("fields are not a list", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '{}', 'u')"),
		converted("fields are null", 165, nil, append(declared(7, "core/garden", "seeds", "null", ""), document(7, "s-000001", "'{}'"))...),
		converted("field has another type", 165, nil, append(declared(7, "core/garden", "seeds", "[{\"name\":\"profile_id\",\"type\":\"number\"},null]", "", "profile_id"), document(7, "s-000001", "'{}'"))...),
		converted("field keys in another case", 165, nil, append(declared(7, "core/garden", "seeds", "[{\"NAME\":\"title\",\"Type\":\"string\",\"extra\":1}]", ""), document(7, "s-000001", "'{}'"))...),
		converted("field key in another case is a number", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[{\"NAME\":5}]', 'u')"),
		converted("field name is a number", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[{\"name\":5,\"type\":\"string\"}]', 'u')"),
		converted("field type is an object", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[null,{\"type\":{}}]', 'u')"),
		converted("field is a number", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[5]', 'u')"),
		converted("collection id is zero", 165, nil, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (0, 'core/garden', 'seeds', '[]', 'u')"),
		converted("focus history", 171, placed, "ALTER TABLE desktops DROP COLUMN focus_history"),
		converted("focus history already kept", 171, placed),
		{name: "99 to 171 in one upgrade", setup: then(at(store.HomeDBFileName, 98), on(store.HomeDBFileName,
			session("a", "a", "last_seen", "'2025-01-02T03:04:05+02:00'"),
			"INSERT INTO endpoints (id, name, ssh_target, profile, created_at, updated_at) VALUES ('e', 'n', 't', 'dev', 'c', 'u')",
		)), mode: "to:171"},
	}
	return found
}
