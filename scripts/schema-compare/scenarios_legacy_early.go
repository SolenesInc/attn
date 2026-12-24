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
		name:  "legacy early " + name,
		setup: then(at(store.HomeDBFileName, from), on(store.HomeDBFileName, rows...)),
		mode:  fmt.Sprintf("to:%d", to),
	}
}

func one(name string, version int, rows ...string) scenario {
	before := version - 1
	if version == 99 {
		before = 97
	}
	return through(fmt.Sprintf("%d %s", version, name), before, version, rows...)
}

func legacyEarlyScenarios() []scenario {
	found := []scenario{
		through("everything from nothing", 0, 99),
		through("everything over the base rows", 0, 99, baseRows...),
		through("a session without an id", 0, 99, "INSERT INTO sessions (label, directory, state_since, state_updated_at, last_seen) VALUES ('l', '/d', '', '', '')"),
		through("an unversioned database with head_sha", 0, 99, append([]string{"ALTER TABLE prs ADD COLUMN head_sha TEXT"}, baseRows...)...),
	}
	found = append(found, legacyEarlyPullRequestScenarios()...)
	found = append(found, legacyEarlyColumnScenarios()...)
	found = append(found, legacyEarlyWorkspaceScenarios()...)
	found = append(found, legacyEarlyTicketScenarios()...)
	found = append(found, legacyEarlyAutomationScenarios()...)
	found = append(found, legacyEarlyDocumentScenarios()...)
	return append(found, legacyEarlyStampScenarios()...)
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

func legacyEarlyPullRequestScenarios() []scenario {
	pr := func(id string, number int) string {
		return fmt.Sprintf("INSERT INTO prs (id, repo, number, title, url, role, state, last_updated, last_polled) VALUES (%s, 'o/r', %d, 't', 'u', 'author', 'w', '', '')", id, number)
	}
	return []scenario{
		one("hosts and ids", 20, pr("'o/r#1'", 1), pr("'ghe:o/r#2'", 2), pr("NULL", 3), pr("x'ff41'", 4), pr("''", 5), pr("7", 6),
			`INSERT INTO pr_interactions (pr_id) VALUES ('o/r#1'), ('ghe:o/r#2'), (NULL), ('')`),
		one("with a host already", 20, "ALTER TABLE prs ADD COLUMN host TEXT NOT NULL DEFAULT 'x'", pr("'o/r#1'", 1)),
		one("an id that the prefix repeats", 20, pr("'o/r#1'", 1), pr("'github.com:o/r#1'", 2)),
		one("an interaction that the prefix repeats", 20, "INSERT INTO pr_interactions (pr_id) VALUES ('a'), ('github.com:a')"),
		one("two rows for one pull request", 20, pr("'a'", 1), pr("'b'", 1)),
	}
}

func legacyEarlyColumnScenarios() []scenario {
	session := "INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES ('s', 'l', '/d', '', '', '')"
	added := func(version int, table, column string) []scenario {
		return []scenario{
			one("adds "+column, version),
			one("finds "+column+" there", version, "ALTER TABLE "+table+" ADD COLUMN "+column+" BLOB"),
		}
	}
	found := []scenario{
		one("keeps the sessions", 21, session),
		one("without its table", 29, "DROP TABLE review_loop_iterations"),
		one("without its table", 28, "DROP TABLE review_loop_iterations"),
		one("adds result_text", 28, "ALTER TABLE review_loop_iterations DROP COLUMN result_text"),
		one("adds the profile", 34, "DROP TABLE endpoints",
			"CREATE TABLE endpoints (id TEXT PRIMARY KEY, name TEXT NOT NULL, ssh_target TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
			"INSERT INTO endpoints (id, name, ssh_target, created_at, updated_at) VALUES ('e', 'n', 't', '', '')"),
		one("finds the profile there", 34),
		one("drops the columns", 33, "INSERT INTO review_comments (id, review_id, filepath, line_start, line_end, content, author, created_at, wont_fix, wont_fix_by) VALUES ('c', 'r', 'f', 1, 2, x'ff', 'a', '', 1, 'me')"),
		one("drops what is left of them", 33, "ALTER TABLE review_comments DROP COLUMN wont_fix_by"),
		one("a column that an index holds", 33, "CREATE INDEX held ON review_comments(wont_fix_by)"),
		one("without its table", 33, "DROP TABLE review_comments"),
		one("adds the columns that are missing", 39, "ALTER TABLE sessions ADD COLUMN agent_driver_run_id TEXT", session),
		one("adds the status and the error", 40, "INSERT INTO workspace_layout_panes (workspace_id, pane_id, kind, title, created_at, updated_at) VALUES ('w', 'p', 'agent', 't', '', '')"),
		one("finds the status there", 40, "ALTER TABLE workspace_layout_panes ADD COLUMN status TEXT"),
		one("drops the label", 48, "INSERT INTO recent_locations (path, label, last_seen, use_count) VALUES ('/a', 'A', '2020-01-02T03:04:05Z', 3), (x'ff', x'fe', '', 'many')"),
		one("finds no label", 48, "ALTER TABLE recent_locations DROP COLUMN label"),
		one("a label that an index holds", 48, "CREATE INDEX held ON recent_locations(label)"),
		one("adds both pins", 92, session),
		one("adds the parent", 92, "ALTER TABLE sessions ADD COLUMN pinned_at TEXT", session),
		one("adds what is missing", 97, "ALTER TABLE sessions ADD COLUMN activity_at TEXT", session),
		one("without its table", 93, "DROP TABLE session_annotation_drafts"),
		one("without rounds", 65, "DROP TABLE presentation_rounds"),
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

func legacyEarlyWorkspaceScenarios() []scenario {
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
		one("makes workspaces", 35, "INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen) VALUES ('s', 'l', '/d', '', '', '')"),
		one("finds workspaces there", 35, "CREATE TABLE workspaces (id TEXT PRIMARY KEY, extra BLOB)", "ALTER TABLE sessions ADD COLUMN workspace_id BLOB"),
		one("layouts", 37, layouts...),
		one("nothing to lay out", 37),
		one("layout panes of another shape", 37, append([]string{"CREATE TABLE workspace_layout_panes (workspace_id TEXT, pane_id TEXT, runtime_id TEXT)"}, layouts...)...),
		one("a pane without a title", 37, session("'s'", "NULL"), "DROP TABLE workspace_panes",
			"CREATE TABLE workspace_panes (session_id TEXT, pane_id TEXT, kind TEXT, title TEXT, created_at TEXT, updated_at TEXT)",
			"INSERT INTO workspace_panes VALUES ('s', 'p', 'main', NULL, '', '')"),
		one("mutes move to workspaces", 41, mutes...),
		one("nothing is muted", 41, workspace("'w'", "''")),
		one("a mute that an index holds", 41, append([]string{}, append(mutes, "CREATE INDEX held ON sessions(muted)")...)...),
		one("adds the column", 45, "INSERT INTO chief_of_staff_dispatches (id, chief_session_id, session_id, workspace_id, brief, label, agent, directory, created_at, updated_at) VALUES ('d', 'c', 's', 'w', 'b', 'l', 'a', '/d', '', '')"),
		one("finds the column there", 45, "ALTER TABLE chief_of_staff_dispatches ADD COLUMN structured_report_json BLOB"),
		one("ranks by age then id", 49, odd...),
		one("ranks many", 49, many),
		one("ranks only the unranked", 49, "ALTER TABLE workspaces ADD COLUMN rank TEXT", workspace("'a'", "'1'"), workspace("'b'", "'2'"), workspace("'c'", "'3'"), "UPDATE workspaces SET rank = 'q' WHERE id = 'a'", "UPDATE workspaces SET rank = '' WHERE id = 'c'"),
		one("a workspace without an id", 49, workspace("'a'", "'1'"), workspace("NULL", "'2'")),
		one("repairs ranks", 50, append([]string{"UPDATE workspaces SET rank = ''"}, odd...)...),
		one("a workspace without an id", 50, workspace("NULL", "'2'")),
		one("renames the backups", 52, append(backups("workspace_context_janitor_backups"), contexts)...),
		one("keeps the new backups", 52, append(append(backups("workspace_context_janitor_backups"), backups("workspace_keeper_compact_backups")...), contexts)...),
		one("finds no backups", 52, "DROP TABLE workspace_context_janitor_backups", "DROP TABLE workspace_contexts"),
		one("adds closed_state", 53),
		one("without dispatches", 53, "DROP TABLE chief_of_staff_dispatches"),
		one("finds closed_state there", 53, "ALTER TABLE chief_of_staff_dispatches ADD COLUMN closed_state BLOB"),
		one("adds pinned", 54, workspace("'w'", "''")),
		one("without workspaces", 54, "DROP TABLE workspaces"),
		one("finds pinned there", 54, "ALTER TABLE workspaces ADD COLUMN pinned BLOB"),
	}
}

func legacyEarlyTicketScenarios() []scenario {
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
		one("drops the review loops", 59, "INSERT INTO settings (key, value) VALUES ('review_loop_model', 'a'), ('review_loop_last_prompt', NULL), ('kept', 'b')",
			"INSERT INTO review_loop_runs (id, source_session_id, repo_path, status, resolved_prompt, iteration_limit, created_at, updated_at) VALUES ('l', 's', '/r', 's', 'p', 1, '', '')"),
		one("owns the unassigned tickets", 66, owned...),
		one("keeps the owners there", 66, append(append([]string{}, owned...), "CREATE TABLE ticket_role_owners (role TEXT, ticket_id TEXT, created_at TEXT, PRIMARY KEY (role, ticket_id))", "INSERT INTO ticket_role_owners VALUES ('chief_of_staff', 'open', 'earlier')")...),
		one("renames handovers", 67, event("a", "handover_submitted", "s", "1"), event("a", "handover", "s", "1"),
			"INSERT INTO ticket_activity (ticket_id, kind, created_at) VALUES ('a', 'handover', '1'), ('a', 'other', '1')"),
		one("adds the token", 71, operation),
		one("without operations", 71, "DROP TABLE delegation_operations"),
		one("finds the token there", 71, "ALTER TABLE delegation_operations ADD COLUMN worktree_token BLOB", operation),
		one("adds the chief", 72, operation),
		one("without operations", 72, "DROP TABLE delegation_operations"),
		one("finds the chief there", 72, "ALTER TABLE delegation_operations ADD COLUMN chief_session_id BLOB", operation),
		one("attributes to roles", 99, roles...),
		one("finds author_role there", 99, append([]string{"ALTER TABLE ticket_events ADD COLUMN author_role TEXT NOT NULL DEFAULT 'kept'"}, roles...)...),
		one("without events", 99, "DROP TABLE ticket_events"),
	}
}

func legacyEarlyAutomationScenarios() []scenario {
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
		one("makes the foundation", 73, tickets),
		one("finds a foundation there", 73, tickets, "DROP TABLE delegation_operations", "ALTER TABLE tickets ADD COLUMN automation_run_id TEXT", "UPDATE tickets SET automation_run_id = id"),
		one("finds definitions of another shape", 73, "CREATE TABLE automation_definitions (id TEXT)", "CREATE TABLE automation_runs (id TEXT)"),
		one("runs that two tickets share", 73, tickets, "ALTER TABLE tickets ADD COLUMN automation_run_id TEXT", "UPDATE tickets SET automation_run_id = 'r'"),
		one("adds the yaml", 75, rows...),
		one("without definitions", 75, "DROP TABLE automation_definitions"),
		one("finds the yaml there", 75, "ALTER TABLE automation_definitions ADD COLUMN spec_yaml BLOB"),
		one("cleans the definitions", 76, append(append([]string{}, rows...), binding74)...),
		one("without definitions", 76, "DROP TABLE automation_definitions"),
		one("without the occurrence events", 76, "DROP TABLE automation_ticket_occurrence_events"),
		one("states runs and bindings", 77, append(append([]string{}, rows...), binding76)...),
		one("without runs", 77, "DROP TABLE automation_runs"),
		one("without the cursors", 77, "DROP TABLE automation_provider_cursors"),
		one("recoverable becomes a state", 79, legacyEarlyRecoverable()...),
		one("without the flag", 79, "ALTER TABLE sessions DROP COLUMN recoverable"),
		one("a flag that an index holds", 79, append(legacyEarlyRecoverable(), "CREATE INDEX held ON sessions(recoverable)")...),
		one("opens the waiting turns", 81, legacyEarlyTurns()...),
		one("finds the turns opened", 81, append([]string{"ALTER TABLE sessions ADD COLUMN turn_opened_at TEXT NOT NULL DEFAULT ''"}, legacyEarlyTurns()...)...),
		one("finds the turns settled", 81, append([]string{"ALTER TABLE sessions ADD COLUMN turn_settled_at TEXT NOT NULL DEFAULT 'kept'"}, legacyEarlyTurns()...)...),
	}
}

func legacyEarlyRecoverable() []string {
	var rows []string
	for i, value := range []string{"1", "0", "2", "'1'", "'yes'", "1.0"} {
		rows = append(rows, fmt.Sprintf("INSERT INTO sessions (id, label, directory, state_since, state_updated_at, last_seen, recoverable) VALUES ('s%d', 'l', '/d', '', '', '', %s)", i, value))
	}
	return rows
}

func legacyEarlyTurns() []string {
	var rows []string
	for i, state := range []string{"'waiting_input'", "'pending_approval'", "'unknown'", "'working'", "'idle'", "x'756e6b6e6f776e'"} {
		rows = append(rows, fmt.Sprintf("INSERT INTO sessions (id, label, directory, state, state_since, state_updated_at, last_seen) VALUES ('s%d', 'l', '/d', %s, 'since %d', '', '')", i, state, i))
	}
	return rows
}
func legacyEarlyDocumentScenarios() []scenario {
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
		return one(name, 89, rows...)
	}
	declared := func(name, fields string) scenario {
		return refused("a declaration "+name, declare("'core/a'", "'ok'", "'[]'"), declare("'core/b'", "'bad'", sql(fields)))
	}
	found := []scenario{
		one("carries the collections", 89, orphanless...),
		one("an orphan with a bad address", 89, carried...),
		one("an empty store", 89),
		one("carried already", 89, "DROP TABLE document_collections", "CREATE TABLE document_collections (id INTEGER, namespace TEXT)"),
		one("without the documents", 89, "DROP TABLE documents"),
		one("without the collections", 89, "DROP TABLE document_collections"),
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
		one("numbers the old documents", 90, append(revisionless("3"), revisionless("12")...)...),
		one("finds revisions there", 90, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/a', 'a', '[]', '')",
			"CREATE TABLE doc_1 (id TEXT PRIMARY KEY, rev TEXT)", "INSERT INTO doc_1 VALUES ('x', 'kept')"),
		one("a collection without its table", 90, append(revisionless("1"), "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (2, 'core/a', 'gone', '[]', '')")...),
	)
}

var legacyEarlyOddStamps = []string{
	"'2020-01-02T03:04:05Z'", "'2020-01-02T03:04:05+02:00'", "'2020-01-02T03:04:05.5-07:30'", "'2020-01-02T03:04:05.000000000Z'",
	"'2020-01-02T3:04:05Z'", "'2020-01-02T03:04:05,25Z'", "'2020-01-02T03:04:05.1234567899999Z'", "'2020-01-02T03:04:05+24:00'",
	"'0000-01-01T00:00:00+01:00'", "'9999-12-31T23:00:00-05:00'", "''", "'soon'", "'2020-01-02 03:04:05'", "'2020-02-30T00:00:00Z'",
	"'2020-01-02t03:04:05z'", "'2020-01-02T03é04:05Z'", "17", "2.5", "x'323032302d30312d30325430333a30343a30355a'", "x'ff'",
	"CAST(x'ff' AS TEXT)",
}

func legacyEarlyStampScenarios() []scenario {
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
		one("restamps the documents", 91, documents...),
		one("nothing to restamp", 91),
		one("a collection without its table", 91, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (5, 'core/a', 'a', '[]', '')"),
		one("a document without a stamp", 91, "INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/a', 'a', '[]', '')",
			"CREATE TABLE doc_1 (id TEXT, created_at TEXT, updated_at TEXT)", "INSERT INTO doc_1 VALUES ('a', '2020-01-02T03:04:05+02:00', '')", "INSERT INTO doc_1 VALUES ('b', '', NULL)"),
		one("restamps jobs and notifications", 94, append(slices.Concat(jobs, notifications), job("NULL"), job("x'ff'"))...),
		one("a job without a stamp", 94, append(loose("jobs", "id TEXT, scheduled_at TEXT, created_at TEXT, updated_at TEXT"), "INSERT INTO jobs VALUES ('a', '', NULL, '')")...),
		one("a notification without a stamp", 94, append(append(loose("notifications", "id TEXT, created_at TEXT, read_at TEXT"), job("'a'")), "INSERT INTO notifications VALUES ('a', '', NULL)")...),
		one("without notifications", 94, "DROP TABLE notifications"),
		one("restamps turns, cursors and listings", 95, turns...),
		one("skips the tables it lacks", 95, append(append([]string{}, sessions...), "DROP TABLE automation_provider_cursors", "DROP TABLE workspaces", "DROP TABLE workflow_runs")...),
		one("a turn table of another shape", 95, loose("delegation_operations", "request_id TEXT")...),
		one("a workspace without a stamp", 95, append(loose("workspaces", "id TEXT, created_at TEXT"), "INSERT INTO workspaces VALUES ('a', NULL)")...),
		one("keys of every type", 95, append(loose("workspaces", "id, created_at TEXT"), "INSERT INTO workspaces VALUES (NULL, "+when+"), (1, "+when+"), (2.5, "+when+"), (x'', "+when+"), (x'ff', "+when+"), (CAST(x'ff' AS TEXT), "+when+"), ('a', "+when+")")...),
	}
}
