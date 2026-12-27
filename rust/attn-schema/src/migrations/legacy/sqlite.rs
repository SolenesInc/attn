//! The code and SQL of the numbered migrations of Go's internal/store/sqlite.go.

use std::collections::{BTreeMap, HashSet};
use std::str;
use std::time::SystemTime;

use attn_foundation::{automode, rankkey};
use attn_garden::garden;
use attn_rt::docstore::{FIRST_REV, Schema, create_collection_table};
use attn_rt::{clock, golang};
use rusqlite::types::{Assign, ToSql, ValueRef};
use rusqlite::{Connection, params};

use super::{legacy_migration_policy, profile_conversion};
use crate::Log;
use crate::documents::{FieldSpec, collection_id, decode_fields, table_name};
use crate::error::{Context, Error, Result};
use crate::go_json::{self, Target};
use crate::scan::{self, Text};
use crate::session_cost::decode_session_cost_state;
use crate::sqlite::{add_missing_column, column_exists, table_exists};

pub(super) const DELEGATION_OPERATIONS_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS delegation_operations (
	request_id TEXT PRIMARY KEY,
	operation_id TEXT NOT NULL UNIQUE,
	request_json TEXT NOT NULL,
	state TEXT NOT NULL,
	progress TEXT NOT NULL,
	session_id TEXT NOT NULL,
	workspace_id TEXT NOT NULL DEFAULT '',
	ticket_id TEXT NOT NULL DEFAULT '',
	worktree_path TEXT NOT NULL DEFAULT '',
	worktree_owned INTEGER NOT NULL DEFAULT 0,
	result_json TEXT NOT NULL DEFAULT '',
	error TEXT NOT NULL DEFAULT '',
	created_at TEXT NOT NULL,
	updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_delegation_operations_operation_id
	ON delegation_operations(operation_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_delegation_operations_active_ticket
	ON delegation_operations(ticket_id)
	WHERE ticket_id != '' AND state IN ('accepted', 'preparing');";

pub(super) const LEGACY_MIGRATION_73_SQL: &str = "
		CREATE TABLE IF NOT EXISTS automation_definitions (
			id TEXT PRIMARY KEY,
			name TEXT NOT NULL,
			enabled INTEGER NOT NULL,
			revision INTEGER NOT NULL,
			spec_json TEXT NOT NULL,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			deleted_at TEXT NOT NULL DEFAULT ''
		);
		CREATE TABLE IF NOT EXISTS automation_occurrences (
			id TEXT PRIMARY KEY,
			definition_id TEXT NOT NULL,
			provider TEXT NOT NULL,
			occurrence_key TEXT NOT NULL,
			subject_key TEXT NOT NULL DEFAULT '',
			observed_at TEXT NOT NULL,
			payload_json TEXT NOT NULL,
			created_at TEXT NOT NULL,
			UNIQUE(definition_id, provider, occurrence_key),
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id)
		);
		CREATE TABLE IF NOT EXISTS automation_runs (
			id TEXT PRIMARY KEY,
			definition_id TEXT NOT NULL,
			occurrence_id TEXT NOT NULL UNIQUE,
			definition_revision INTEGER NOT NULL,
			snapshot_json TEXT NOT NULL,
			state TEXT NOT NULL,
			last_error TEXT NOT NULL DEFAULT '',
			ticket_id TEXT NOT NULL,
			session_id TEXT NOT NULL,
			workspace_id TEXT NOT NULL,
			pane_id TEXT NOT NULL,
			resolved_location_json TEXT NOT NULL DEFAULT '',
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			delivered_at TEXT NOT NULL DEFAULT '',
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id),
			FOREIGN KEY(occurrence_id) REFERENCES automation_occurrences(id)
		);
		CREATE INDEX IF NOT EXISTS idx_automation_runs_definition_created
			ON automation_runs(definition_id, created_at DESC);
	";

const MIGRATION_99_SQL: &str = "
		UPDATE ticket_events SET author_role = (
			SELECT ro.role FROM ticket_role_owners ro
			WHERE ro.ticket_id = ticket_events.ticket_id
				AND ro.created_at = ticket_events.created_at
			LIMIT 1
		)
		WHERE kind IN ('created', 'assigned', 'status_changed') AND EXISTS (
			SELECT 1 FROM ticket_role_owners ro
			WHERE ro.ticket_id = ticket_events.ticket_id
				AND ro.created_at = ticket_events.created_at
		);

		DELETE FROM ticket_subscriptions
		WHERE EXISTS (
			SELECT 1 FROM ticket_events e
			WHERE e.ticket_id = ticket_subscriptions.ticket_id
				AND e.author_role != ''
				AND e.author = ticket_subscriptions.identity
				AND e.created_at = ticket_subscriptions.created_at
		);

		DROP VIEW IF EXISTS ticket_participants;
		CREATE VIEW ticket_participants (ticket_id, identity) AS
			SELECT id, assignee FROM tickets WHERE assignee != ''
			UNION
			SELECT e.ticket_id, e.author FROM ticket_events e
			WHERE e.author != '' AND e.kind != 'commented' AND e.author_role = ''
			UNION
			SELECT e.ticket_id, ('role:' || e.author_role) FROM ticket_events e
			WHERE e.kind != 'commented' AND e.author_role != ''
			UNION
			SELECT ticket_id, identity FROM ticket_subscriptions WHERE identity != ''
			UNION
			SELECT ticket_id, ('role:' || role) FROM ticket_role_owners WHERE role != '';
";

fn add_column_to_existing(conn: &Connection, table: &str, column: &str, add: &str) -> Result<()> {
    if !table_exists(conn, table)? {
        return Ok(());
    }
    add_missing_column(conn, table, column, add)
}

pub(super) fn apply_migration_20(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "prs",
        "host",
        "ALTER TABLE prs ADD COLUMN host TEXT NOT NULL DEFAULT 'github.com'",
    )?;
    conn.execute_batch("UPDATE prs SET id = 'github.com:' || id WHERE id NOT LIKE '%:%'")?;
    conn.execute_batch(
        "UPDATE pr_interactions SET pr_id = 'github.com:' || pr_id WHERE pr_id NOT LIKE '%:%'",
    )?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_prs_host_repo_number ON prs(host, repo, number)",
    )?;
    Ok(())
}

pub(super) fn apply_migration_21(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "agent",
        "ALTER TABLE sessions ADD COLUMN agent TEXT NOT NULL DEFAULT 'codex'",
    )
}

pub(super) fn apply_migration_22(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "recoverable",
        "ALTER TABLE sessions ADD COLUMN recoverable INTEGER NOT NULL DEFAULT 0",
    )
}

pub(super) fn apply_migration_23(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "resume_session_id",
        "ALTER TABLE sessions ADD COLUMN resume_session_id TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_28(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "review_loop_iterations",
        "result_text",
        "ALTER TABLE review_loop_iterations ADD COLUMN result_text TEXT",
    )
}

pub(super) fn apply_migration_29(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "review_loop_iterations",
        "change_stats_json",
        "ALTER TABLE review_loop_iterations ADD COLUMN change_stats_json TEXT",
    )
}

pub(super) fn apply_migration_31(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "endpoint_id",
        "ALTER TABLE sessions ADD COLUMN endpoint_id TEXT",
    )
}

pub(super) fn apply_migration_33(conn: &Connection) -> Result<()> {
    for column in ["wont_fix", "wont_fix_by", "wont_fix_at"] {
        if column_exists(conn, "review_comments", column)? {
            conn.execute_batch(&format!("ALTER TABLE review_comments DROP COLUMN {column}"))?;
        }
    }
    Ok(())
}

pub(super) fn apply_migration_34(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "endpoints",
        "profile",
        "ALTER TABLE endpoints ADD COLUMN profile TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_35(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS workspaces (
		id TEXT PRIMARY KEY,
		title TEXT NOT NULL,
		directory TEXT NOT NULL,
		created_at TEXT NOT NULL
	)",
    )?;
    add_missing_column(
        conn,
        "sessions",
        "workspace_id",
        "ALTER TABLE sessions ADD COLUMN workspace_id TEXT",
    )?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_sessions_workspace_id ON sessions(workspace_id)",
    )?;
    Ok(())
}

pub(super) fn apply_migration_37(conn: &Connection) -> Result<()> {
    Ok(conn.execute_batch(r#"
		CREATE TABLE IF NOT EXISTS workspace_layouts (
			workspace_id TEXT PRIMARY KEY,
			active_pane_id TEXT NOT NULL,
			layout_json TEXT NOT NULL,
			updated_at TEXT NOT NULL
		);
		CREATE TABLE IF NOT EXISTS workspace_layout_panes (
			workspace_id TEXT NOT NULL,
			pane_id TEXT NOT NULL,
			runtime_id TEXT NOT NULL DEFAULT '',
			session_id TEXT,
			kind TEXT NOT NULL,
			title TEXT NOT NULL,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			PRIMARY KEY (workspace_id, pane_id)
		);
		CREATE INDEX IF NOT EXISTS idx_workspace_layout_panes_runtime_id
			ON workspace_layout_panes(runtime_id);
		CREATE TABLE IF NOT EXISTS session_workspaces (
			session_id TEXT PRIMARY KEY,
			active_pane_id TEXT NOT NULL,
			layout_json TEXT NOT NULL,
			updated_at TEXT NOT NULL
		);
		CREATE TABLE IF NOT EXISTS workspace_panes (
			session_id TEXT NOT NULL,
			pane_id TEXT NOT NULL,
			runtime_id TEXT NOT NULL DEFAULT '',
			kind TEXT NOT NULL,
			title TEXT NOT NULL,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			PRIMARY KEY (session_id, pane_id)
		);

		INSERT OR IGNORE INTO workspaces (id, title, directory, created_at)
		SELECT 'workspace-' || id, label, directory, datetime('now')
		FROM sessions
		WHERE workspace_id IS NULL OR workspace_id = '';
		UPDATE sessions
		SET workspace_id = 'workspace-' || id
		WHERE workspace_id IS NULL OR workspace_id = '';
		INSERT OR IGNORE INTO workspaces (id, title, directory, created_at)
		SELECT workspace_id, label, directory, datetime('now')
		FROM sessions
		WHERE workspace_id IS NOT NULL AND workspace_id != '';

		INSERT OR IGNORE INTO workspace_layout_panes (
			workspace_id, pane_id, runtime_id, session_id, kind, title, created_at, updated_at
		)
		SELECT s.workspace_id, 'pane-' || p.session_id, p.session_id, p.session_id,
			'agent',
			CASE WHEN p.title = 'Session' THEN 'Agent' ELSE p.title END,
			p.created_at, p.updated_at
		FROM workspace_panes p
		JOIN sessions s ON s.id = p.session_id
		WHERE p.kind = 'main';

		INSERT OR IGNORE INTO workspace_layouts (workspace_id, active_pane_id, layout_json, updated_at)
		SELECT workspace_id, 'pane-' || id, '{"type":"pane","pane_id":"pane-' || id || '"}', datetime('now')
		FROM sessions WHERE workspace_id IS NOT NULL AND workspace_id != '';
		INSERT OR IGNORE INTO workspace_layout_panes (
			workspace_id, pane_id, runtime_id, session_id, kind, title, created_at, updated_at
		)
		SELECT workspace_id, 'pane-' || id, id, id, 'agent', 'Agent', datetime('now'), datetime('now')
		FROM sessions WHERE workspace_id IS NOT NULL AND workspace_id != '';

		DROP TABLE IF EXISTS canvas_workspace_panels;
		DROP TABLE IF EXISTS workspace_panes;
		DROP TABLE IF EXISTS session_workspaces;
	"#)?)
}

pub(super) fn apply_migration_38(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "agent_metadata",
        "ALTER TABLE sessions ADD COLUMN agent_metadata TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_39(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "agent_driver_plugin_name",
        "ALTER TABLE sessions ADD COLUMN agent_driver_plugin_name TEXT NOT NULL DEFAULT ''",
    )?;
    add_missing_column(
        conn,
        "sessions",
        "agent_driver_run_id",
        "ALTER TABLE sessions ADD COLUMN agent_driver_run_id TEXT NOT NULL DEFAULT ''",
    )?;
    add_missing_column(
        conn,
        "sessions",
        "agent_driver_report_seq",
        "ALTER TABLE sessions ADD COLUMN agent_driver_report_seq INTEGER NOT NULL DEFAULT 0",
    )
}

pub(super) fn apply_migration_40(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "workspace_layout_panes",
        "status",
        "ALTER TABLE workspace_layout_panes ADD COLUMN status TEXT NOT NULL DEFAULT 'ready'",
    )?;
    add_missing_column(
        conn,
        "workspace_layout_panes",
        "error",
        "ALTER TABLE workspace_layout_panes ADD COLUMN error TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_41(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "workspaces",
        "muted",
        "ALTER TABLE workspaces ADD COLUMN muted INTEGER NOT NULL DEFAULT 0",
    )?;
    if column_exists(conn, "sessions", "muted")? {
        conn.execute_batch(
            "
			UPDATE workspaces
			SET muted = 1
			WHERE id IN (
				SELECT DISTINCT workspace_id
				FROM sessions
				WHERE muted = 1
					AND workspace_id IS NOT NULL
					AND workspace_id != ''
			)
		",
        )?;
        conn.execute_batch("ALTER TABLE sessions DROP COLUMN muted")?;
    }
    Ok(())
}

pub(super) fn apply_migration_45(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "chief_of_staff_dispatches",
        "structured_report_json",
        "
		ALTER TABLE chief_of_staff_dispatches
			ADD COLUMN structured_report_json TEXT NOT NULL DEFAULT ''
	",
    )
}

pub(super) fn apply_migration_48(conn: &Connection) -> Result<()> {
    if column_exists(conn, "recent_locations", "label")? {
        conn.execute_batch("ALTER TABLE recent_locations DROP COLUMN label")?;
    }
    Ok(())
}

pub(super) fn apply_migration_49(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "workspaces",
        "rank",
        "ALTER TABLE workspaces ADD COLUMN rank TEXT NOT NULL DEFAULT ''",
    )?;

    let mut ids = Vec::new();
    {
        let mut statement =
            conn.prepare("SELECT id FROM workspaces WHERE rank = '' ORDER BY created_at, id")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            ids.push(scan::text(row, 0)?);
        }
    }
    for (id, rank) in ids.iter().zip(rankkey::seed(ids.len())) {
        conn.execute("UPDATE workspaces SET rank = ? WHERE id = ?", (rank, id))?;
    }
    Ok(())
}

pub(super) fn apply_migration_52(conn: &Connection) -> Result<()> {
    let old_exists = table_exists(conn, "workspace_context_janitor_backups")?;
    let new_exists = table_exists(conn, "workspace_keeper_compact_backups")?;
    match (old_exists, new_exists) {
        (true, false) => conn.execute_batch(
            "ALTER TABLE workspace_context_janitor_backups RENAME TO workspace_keeper_compact_backups",
        )?,
        (true, true) => conn.execute_batch("DROP TABLE workspace_context_janitor_backups")?,
        (false, _) => {}
    }
    if table_exists(conn, "workspace_contexts")? {
        conn.execute_batch(
            "UPDATE workspace_contexts SET updated_by_session_id = 'attn-keeper' WHERE updated_by_session_id = 'attn-janitor'",
        )?;
    }
    Ok(())
}

pub(super) fn apply_migration_53(conn: &Connection) -> Result<()> {
    add_column_to_existing(
        conn,
        "chief_of_staff_dispatches",
        "closed_state",
        "ALTER TABLE chief_of_staff_dispatches ADD COLUMN closed_state TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_54(conn: &Connection) -> Result<()> {
    add_column_to_existing(
        conn,
        "workspaces",
        "pinned",
        "ALTER TABLE workspaces ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
    )
}

pub(super) fn apply_migration_57(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "tickets",
        "resume_session_id",
        "ALTER TABLE tickets ADD COLUMN resume_session_id TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_60(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "tickets",
        "reconciled_at",
        "ALTER TABLE tickets ADD COLUMN reconciled_at TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_64(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "closed_intentionally_at",
        "ALTER TABLE sessions ADD COLUMN closed_intentionally_at TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_65(conn: &Connection) -> Result<()> {
    add_column_to_existing(
        conn,
        "presentation_rounds",
        "verdict",
        "ALTER TABLE presentation_rounds ADD COLUMN verdict TEXT",
    )
}

pub(super) fn apply_migration_71(conn: &Connection) -> Result<()> {
    add_column_to_existing(
        conn,
        "delegation_operations",
        "worktree_token",
        "ALTER TABLE delegation_operations ADD COLUMN worktree_token TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_72(conn: &Connection) -> Result<()> {
    add_column_to_existing(
        conn,
        "delegation_operations",
        "chief_session_id",
        "ALTER TABLE delegation_operations ADD COLUMN chief_session_id TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_73(conn: &Connection) -> Result<()> {
    conn.execute_batch(LEGACY_MIGRATION_73_SQL)?;
    conn.execute_batch(DELEGATION_OPERATIONS_SCHEMA)?;
    apply_migration_71(conn)?;
    apply_migration_72(conn)?;
    add_missing_column(
        conn,
        "tickets",
        "automation_run_id",
        "ALTER TABLE tickets ADD COLUMN automation_run_id TEXT",
    )?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_tickets_automation_run ON tickets(automation_run_id) WHERE automation_run_id IS NOT NULL",
    )?;
    Ok(())
}

pub(super) fn apply_migration_75(conn: &Connection) -> Result<()> {
    add_column_to_existing(
        conn,
        "automation_definitions",
        "spec_yaml",
        "ALTER TABLE automation_definitions ADD COLUMN spec_yaml TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_76(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "automation_definitions")? {
        return Ok(());
    }
    for statement in [
        "DELETE FROM automation_ticket_occurrence_events",
        "DELETE FROM automation_runs",
        "DELETE FROM automation_occurrences",
        "DELETE FROM automation_continuity_bindings",
        "DELETE FROM automation_review_request_edges",
        "DELETE FROM automation_provider_cursors",
        "DROP TABLE automation_definitions",
        "CREATE TABLE automation_definitions (
			id TEXT PRIMARY KEY,
			name TEXT NOT NULL,
			enabled INTEGER NOT NULL,
			revision INTEGER NOT NULL,
			spec_json TEXT NOT NULL,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			deleted_at TEXT NOT NULL DEFAULT ''
		)",
        "UPDATE tickets SET automation_run_id = NULL WHERE automation_run_id IS NOT NULL",
    ] {
        conn.execute_batch(statement)?;
    }
    Ok(())
}

pub(super) fn apply_migration_77(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "automation_runs")? {
        return Ok(());
    }
    for statement in [
        "DELETE FROM automation_ticket_occurrence_events",
        "DELETE FROM automation_runs",
        "DELETE FROM automation_occurrences",
        "DELETE FROM automation_continuity_bindings",
        "DELETE FROM automation_review_request_edges",
        "DELETE FROM automation_provider_cursors",
        "UPDATE tickets SET automation_run_id = NULL WHERE automation_run_id IS NOT NULL",
        "DROP TABLE automation_runs",
        "CREATE TABLE automation_runs (
			id TEXT PRIMARY KEY,
			definition_id TEXT NOT NULL,
			occurrence_id TEXT NOT NULL UNIQUE,
			definition_revision INTEGER NOT NULL,
			snapshot_json TEXT NOT NULL,
			state TEXT NOT NULL,
			cancel_reason TEXT NOT NULL DEFAULT '',
			attempts INTEGER NOT NULL DEFAULT 0,
			last_error TEXT NOT NULL DEFAULT '',
			ticket_id TEXT NOT NULL,
			session_id TEXT NOT NULL,
			workspace_id TEXT NOT NULL,
			pane_id TEXT NOT NULL,
			resolved_location_json TEXT NOT NULL DEFAULT '',
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			delivered_at TEXT NOT NULL DEFAULT '',
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id),
			FOREIGN KEY(occurrence_id) REFERENCES automation_occurrences(id)
		)",
        "CREATE INDEX idx_automation_runs_definition_created
			ON automation_runs(definition_id, created_at DESC)",
        "DROP TABLE automation_continuity_bindings",
        "CREATE TABLE automation_continuity_bindings (
			id TEXT PRIMARY KEY,
			definition_id TEXT NOT NULL,
			continuity_key TEXT NOT NULL,
			ticket_id TEXT NOT NULL,
			session_id TEXT NOT NULL,
			workspace_id TEXT NOT NULL,
			pane_id TEXT NOT NULL,
			status TEXT NOT NULL DEFAULT 'active',
			released_reason TEXT NOT NULL DEFAULT '',
			released_at TEXT NOT NULL DEFAULT '',
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id)
		)",
        "CREATE UNIQUE INDEX idx_automation_bindings_active
			ON automation_continuity_bindings(definition_id, continuity_key) WHERE status='active'",
        "DROP TABLE automation_review_request_edges",
        "CREATE TABLE automation_review_request_edges (
			definition_id TEXT NOT NULL,
			subject_key TEXT NOT NULL,
			host TEXT NOT NULL,
			active INTEGER NOT NULL DEFAULT 0,
			cycle INTEGER NOT NULL DEFAULT 0,
			last_observed_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			PRIMARY KEY(definition_id, subject_key),
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id)
		)",
        "CREATE INDEX idx_automation_review_edges_host
			ON automation_review_request_edges(definition_id, host, active)",
    ] {
        conn.execute_batch(statement)?;
    }
    Ok(())
}

pub(super) fn apply_migration_78(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "launch_intent",
        "ALTER TABLE sessions ADD COLUMN launch_intent TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_79(conn: &Connection) -> Result<()> {
    if !column_exists(conn, "sessions", "recoverable")? {
        return Ok(());
    }
    conn.execute_batch("UPDATE sessions SET state = 'recoverable' WHERE recoverable = 1")?;
    conn.execute_batch("ALTER TABLE sessions DROP COLUMN recoverable")?;
    Ok(())
}

pub(super) fn apply_migration_81(conn: &Connection) -> Result<()> {
    let has_opened = column_exists(conn, "sessions", "turn_opened_at")?;
    add_missing_column(
        conn,
        "sessions",
        "turn_settled_at",
        "ALTER TABLE sessions ADD COLUMN turn_settled_at TEXT NOT NULL DEFAULT ''",
    )?;
    if has_opened {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE sessions ADD COLUMN turn_opened_at TEXT NOT NULL DEFAULT ''")?;
    conn.execute_batch(
        "
		UPDATE sessions SET turn_opened_at = state_since
		 WHERE state IN ('waiting_input', 'pending_approval', 'unknown')",
    )?;
    Ok(())
}

pub(super) fn apply_migration_85(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "turn_snoozed_until",
        "ALTER TABLE sessions ADD COLUMN turn_snoozed_until TEXT NOT NULL DEFAULT ''",
    )
}

struct V88Collection {
    namespace: Text,
    collection: Text,
    fields: Vec<FieldSpec>,
    fields_json: Text,
    updated_at: Text,
}

pub(super) fn apply_migration_89(conn: &Connection) -> Result<()> {
    if column_exists(conn, "document_collections", "id")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE document_collections RENAME TO document_collections_v88")?;
    conn.execute_batch(
        "CREATE TABLE document_collections (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    namespace   TEXT NOT NULL,
    collection  TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL
)",
    )?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX idx_document_collections_address
    ON document_collections(namespace, collection)",
    )?;

    let mut carried = 0;
    for c in read_v88_collections(conn)? {
        carried += carry_v88_collection(conn, &c)
            .context(|| format!("carrying {}/{} across", c.namespace, c.collection))?;
    }

    let sql = "SELECT COUNT(*) FROM documents";
    let stored = scan::one_row(conn, sql, [], |row| scan::int(row, 0))?;
    if carried != stored {
        return Err(Error::new(format!(
            "carried {carried} of {stored} stored documents; refusing to drop the rest"
        )));
    }

    conn.execute_batch("DROP TABLE documents")?;
    conn.execute_batch("DROP TABLE document_collections_v88")?;
    Ok(())
}

pub(super) fn apply_migration_90(conn: &Connection) -> Result<()> {
    for id in collection_table_ids(conn)? {
        let table = table_name(id);
        let has = column_exists(conn, &table, "rev")
            .context(|| format!("checking {table} for a revision column"))?;
        if has {
            continue;
        }
        conn.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN rev INTEGER NOT NULL DEFAULT {FIRST_REV}"
        ))
        .context(|| format!("adding a revision column to {table}"))?;
    }
    Ok(())
}

pub(super) fn apply_migration_92(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "pinned_at",
        "ALTER TABLE sessions ADD COLUMN pinned_at TEXT NOT NULL DEFAULT ''",
    )?;
    add_missing_column(
        conn,
        "sessions",
        "parent_session_id",
        "ALTER TABLE sessions ADD COLUMN parent_session_id TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_93(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "session_annotation_drafts",
        "note",
        "ALTER TABLE session_annotation_drafts ADD COLUMN note TEXT NOT NULL DEFAULT ''",
    )
}

pub(super) fn apply_migration_96(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "sessions",
        "context_window_cap",
        "ALTER TABLE sessions ADD COLUMN context_window_cap INTEGER NOT NULL DEFAULT 0",
    )
}

pub(super) fn apply_migration_97(conn: &Connection) -> Result<()> {
    for column in ["activity", "activity_at", "activity_cursor"] {
        add_missing_column(
            conn,
            "sessions",
            column,
            &format!("ALTER TABLE sessions ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"),
        )?;
    }
    Ok(())
}

pub(super) fn apply_migration_99(conn: &Connection) -> Result<()> {
    add_missing_column(
        conn,
        "ticket_events",
        "author_role",
        "ALTER TABLE ticket_events ADD COLUMN author_role TEXT NOT NULL DEFAULT ''",
    )?;
    Ok(conn.execute_batch(MIGRATION_99_SQL)?)
}

pub(super) fn apply_migration_91(conn: &Connection, log: Log<'_>) -> Result<()> {
    let mut unreadable = 0;
    for id in collection_table_ids(conn)? {
        let table = table_name(id);
        unreadable += restamp_table(conn, &table, "id", &["created_at", "updated_at"])
            .context(|| format!("restamping {table}"))?;
    }
    unreadable += restamp_table(conn, "document_collections", "id", &["updated_at"])
        .context(|| "restamping document_collections".to_string())?;
    if unreadable > 0 {
        log(format!(
            "[store] migration 91: left {unreadable} document timestamp(s) as they were; they are not RFC3339 and cannot be re-encoded"
        ));
    }
    Ok(())
}

fn collection_table_ids(conn: &Connection) -> Result<Vec<i64>> {
    let mut statement = conn.prepare("SELECT id FROM document_collections")?;
    let mut rows = statement.query([])?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        ids.push(scan::int(row, 0)?);
    }
    Ok(ids)
}

pub(super) fn apply_migration_94(conn: &Connection, log: Log<'_>) -> Result<()> {
    let mut unreadable = restamp_table(
        conn,
        "jobs",
        "id",
        &["scheduled_at", "created_at", "updated_at"],
    )
    .context(|| "restamping jobs".to_string())?;
    unreadable += restamp_table(conn, "notifications", "id", &["created_at", "read_at"])
        .context(|| "restamping notifications".to_string())?;
    if unreadable > 0 {
        log(format!(
            "[store] migration 94: left {unreadable} job/notification timestamp(s) as they were; they are not RFC3339 and cannot be re-encoded"
        ));
    }
    Ok(())
}

pub(super) fn apply_migration_95(conn: &Connection, log: Log<'_>) -> Result<()> {
    let restamps: [(&str, &str, &[&str]); 8] = [
        (
            "sessions",
            "id",
            &["turn_opened_at", "turn_settled_at", "turn_snoozed_until"],
        ),
        ("automation_provider_cursors", "rowid", &["observed_at"]),
        (
            "automation_review_request_edges",
            "rowid",
            &["last_observed_at"],
        ),
        (
            "delegation_operations",
            "request_id",
            &["created_at", "updated_at"],
        ),
        ("endpoints", "id", &["created_at", "updated_at"]),
        ("workspaces", "id", &["created_at"]),
        (
            "workspace_layout_panes",
            "rowid",
            &["created_at", "updated_at"],
        ),
        ("workflow_runs", "run_id", &["created_at"]),
    ];
    let mut unreadable = 0;
    for (table, key, columns) in restamps {
        if !table_exists(conn, table).context(|| format!("checking for {table}"))? {
            continue;
        }
        unreadable +=
            restamp_table(conn, table, key, columns).context(|| format!("restamping {table}"))?;
    }
    if unreadable > 0 {
        log(format!(
            "[store] migration 95: left {unreadable} turn/cursor/listing timestamp(s) as they were; they are not RFC3339 and cannot be re-encoded"
        ));
    }
    Ok(())
}

enum Held {
    Null,
    Integer(i64),
    Real(f64),
    Text(Vec<u8>),
    Blob(Vec<u8>),
}

impl From<ValueRef<'_>> for Held {
    fn from(value: ValueRef<'_>) -> Held {
        match value {
            ValueRef::Null => Held::Null,
            ValueRef::Integer(number) => Held::Integer(number),
            ValueRef::Real(number) => Held::Real(number),
            ValueRef::Text(bytes) => Held::Text(bytes.to_vec()),
            ValueRef::Blob(bytes) => Held::Blob(bytes.to_vec()),
        }
    }
}

impl ToSql for Held {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let value = match self {
            Held::Null => ValueRef::Null,
            Held::Integer(number) => ValueRef::Integer(*number),
            Held::Real(number) => ValueRef::Real(*number),
            Held::Text(bytes) => ValueRef::Text(bytes),
            Held::Blob(bytes) => ValueRef::Blob(bytes),
        };
        value.to_sql(to)
    }
}

fn restamped(stamp: &[u8]) -> Option<String> {
    let parsed = golang::timeparse::rfc3339(stamp).ok()?;
    Some(golang::sortable(parsed))
}

fn restamp_table(conn: &Connection, table: &str, key: &str, columns: &[&str]) -> Result<usize> {
    let mut pending: Vec<(Held, Vec<Text>)> = Vec::new();
    {
        let mut statement = conn.prepare(&format!(
            "SELECT {key}, {} FROM {table}",
            columns.join(", ")
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let held = Held::from(row.get_ref(0)?);
            let stamps = (1..=columns.len())
                .map(|column| scan::text(row, column))
                .collect::<Result<Vec<_>>>()?;
            pending.push((held, stamps));
        }
    }

    let mut unreadable = 0;
    for (held, stamps) in pending {
        let mut sets = Vec::with_capacity(columns.len());
        let mut args: Vec<Held> = Vec::with_capacity(columns.len() + 1);
        for (column, stamp) in columns.iter().zip(&stamps) {
            if stamp.is_empty() {
                continue;
            }
            let Some(encoded) = restamped(&stamp.0) else {
                unreadable += 1;
                continue;
            };
            if *stamp == encoded.as_str() {
                continue;
            }
            sets.push(format!("{column} = ?"));
            args.push(Held::Text(encoded.into_bytes()));
        }
        if sets.is_empty() {
            continue;
        }
        args.push(held);
        conn.execute(
            &format!("UPDATE {table} SET {} WHERE {key} = ?", sets.join(", ")),
            rusqlite::params_from_iter(args),
        )?;
    }
    Ok(unreadable)
}

fn read_v88_collections(conn: &Connection) -> Result<Vec<V88Collection>> {
    let mut out = Vec::new();
    {
        let mut statement = conn.prepare(
            "SELECT namespace, collection, fields_json, updated_at
        FROM document_collections_v88 ORDER BY namespace, collection",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let namespace = scan::text(row, 0)?;
            let collection = scan::text(row, 1)?;
            let fields_json = scan::text(row, 2)?;
            let updated_at = scan::text(row, 3)?;
            let fields = decode_fields(&fields_json.0)
                .context(|| format!("reading the declaration of {namespace}/{collection}"))?;
            out.push(V88Collection {
                namespace,
                collection,
                fields,
                fields_json,
                updated_at,
            });
        }
    }

    let mut statement = conn.prepare(
        "SELECT d.namespace, d.collection, MAX(d.updated_at)
        FROM documents d
       WHERE NOT EXISTS (SELECT 1 FROM document_collections_v88 c
                          WHERE c.namespace = d.namespace AND c.collection = d.collection)
       GROUP BY d.namespace, d.collection
       ORDER BY d.namespace, d.collection",
    )?;
    let mut orphans = statement.query([])?;
    while let Some(row) = orphans.next()? {
        out.push(V88Collection {
            namespace: scan::text(row, 0)?,
            collection: scan::text(row, 1)?,
            fields: Vec::new(),
            fields_json: Text::from("[]"),
            updated_at: scan::text(row, 2)?,
        });
    }
    Ok(out)
}

fn carry_v88_collection(conn: &Connection, c: &V88Collection) -> Result<i64> {
    let fields: Vec<(&str, &str)> = c
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.r#type.as_str()))
        .collect();
    let schema = Schema::declare(&c.namespace.lossy(), &c.collection.lossy(), &fields, &[])
        .map_err(|err| Error::new(err.to_string()))?;
    conn.execute(
        "INSERT INTO document_collections (namespace, collection, fields_json, updated_at) VALUES (?, ?, ?, ?)",
        (&c.namespace, &c.collection, &c.fields_json, &c.updated_at),
    )?;
    let table = table_name(conn.last_insert_rowid());
    create_collection_table(conn, &table, &schema.fields)?;
    let moved = conn.execute(
        &format!(
            "INSERT INTO {table} (id, body, created_at, updated_at)\n        SELECT id, body, created_at, updated_at FROM documents WHERE namespace = ? AND collection = ?"
        ),
        (&c.namespace, &c.collection),
    )?;
    Ok(moved as i64)
}

pub(super) fn now() -> SystemTime {
    clock::process().wall()
}

pub(super) fn add_missing_columns(
    conn: &Connection,
    table: &str,
    columns: &[(&str, &str)],
) -> Result<()> {
    for (column, definition) in columns {
        let add = format!("ALTER TABLE {table} ADD COLUMN {column} {definition}");
        add_missing_column(conn, table, column, &add)?;
    }
    Ok(())
}

pub(super) const MIGRATION_101_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS agent_messages (
			id TEXT PRIMARY KEY,
			sender_session_id TEXT NOT NULL,
			target_session_id TEXT NOT NULL,
			content TEXT NOT NULL,
			created_at TEXT NOT NULL,
			delivered_at TEXT NOT NULL DEFAULT ''
		);
		CREATE INDEX IF NOT EXISTS idx_agent_messages_target_queued
			ON agent_messages(target_session_id, delivered_at, created_at, id);
		CREATE INDEX IF NOT EXISTS idx_agent_messages_sender_created
			ON agent_messages(sender_session_id, target_session_id, created_at);
		DROP TABLE IF EXISTS chief_of_staff_dispatch_messages;
	";

pub(super) const MIGRATION_104_SQL: &str = r"CREATE TABLE IF NOT EXISTS supervised_parks (
    child           TEXT PRIMARY KEY,
    parked_at       TEXT NOT NULL,
    restart_attempt INTEGER NOT NULL DEFAULT 0,
    exit_at         TEXT NOT NULL DEFAULT '',
    exit_code       INTEGER,
    exit_signal     TEXT NOT NULL DEFAULT '',
    exit_error      TEXT NOT NULL DEFAULT ''
);";

pub(super) const MIGRATION_109_SQL: &str = r"CREATE TABLE IF NOT EXISTS automode_config (
    id               INTEGER PRIMARY KEY CHECK (id = 1),
    enabled_default  INTEGER NOT NULL DEFAULT 1,
    environment      TEXT NOT NULL DEFAULT '[]',
    allow_patterns   TEXT NOT NULL DEFAULT '[]',
    hard_deny        TEXT NOT NULL DEFAULT '[]',
    classifier_model TEXT NOT NULL DEFAULT '',
    escalation_model TEXT NOT NULL DEFAULT '',
    updated_at       TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS automode_proposals (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT NOT NULL,
    target      TEXT NOT NULL DEFAULT '',
    value       TEXT NOT NULL,
    proposed_by TEXT NOT NULL DEFAULT '',
    state       TEXT NOT NULL DEFAULT 'pending',
    created_at  TEXT NOT NULL,
    resolved_at TEXT NOT NULL DEFAULT ''
);
-- The review list: everything still pending, oldest first.
CREATE INDEX IF NOT EXISTS idx_automode_proposals_state ON automode_proposals(state, id);
CREATE TABLE IF NOT EXISTS automode_denials (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL DEFAULT '',
    tool       TEXT NOT NULL DEFAULT '',
    signature  TEXT NOT NULL DEFAULT '',
    reason     TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_automode_denials_recent ON automode_denials(id DESC);";

pub(super) const MIGRATION_111_SQL: &str = r"CREATE UNIQUE INDEX IF NOT EXISTS
    idx_automode_proposals_pending_ask
    ON automode_proposals(kind, target, value, proposed_by)
    WHERE state = 'pending';";

pub(super) const MIGRATION_117_SQL: &str = r"
		CREATE INDEX IF NOT EXISTS idx_automation_runs_session_created
			ON automation_runs(session_id, created_at DESC, id DESC);
		CREATE INDEX IF NOT EXISTS idx_automation_runs_ticket_created
			ON automation_runs(ticket_id, created_at DESC, id DESC);
	";

pub(super) const MIGRATION_118_SQL: &str = r"
		INSERT OR IGNORE INTO settings (key, value)
			SELECT 'gardenScale', value FROM settings WHERE key = 'ticketBoardScale';
		DELETE FROM settings WHERE key = 'ticketBoardScale';
	";

pub(super) const MIGRATION_120_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS garden_seed_watches (
			watcher_session_id TEXT NOT NULL,
			seed_id TEXT NOT NULL,
			created_at TEXT NOT NULL,
			PRIMARY KEY(watcher_session_id, seed_id)
		);
		CREATE INDEX IF NOT EXISTS idx_garden_seed_watches_seed
			ON garden_seed_watches(seed_id, watcher_session_id);
		CREATE TABLE IF NOT EXISTS garden_seed_bells (
			watcher_session_id TEXT NOT NULL,
			seed_id TEXT NOT NULL,
			event_kind TEXT NOT NULL,
			message_id TEXT NOT NULL UNIQUE,
			created_at TEXT NOT NULL,
			PRIMARY KEY(watcher_session_id, seed_id)
		);
	";

pub(super) const MIGRATION_122_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS legacy_ticket_recovery_runs (
			version                 INTEGER PRIMARY KEY,
			state                   TEXT NOT NULL,
			inventory_json          TEXT NOT NULL,
			counts_json             TEXT NOT NULL DEFAULT '{}',
			warning_notification_id TEXT NOT NULL DEFAULT '',
			started_at              TEXT NOT NULL,
			recovery_at             TEXT NOT NULL,
			finished_at             TEXT NOT NULL DEFAULT '',
			terminal_error          TEXT NOT NULL DEFAULT ''
		);
		CREATE TABLE IF NOT EXISTS legacy_ticket_recovery_sources (
			run_version INTEGER NOT NULL,
			path        TEXT NOT NULL,
			family      TEXT NOT NULL,
			size        INTEGER NOT NULL,
			mod_time_ns INTEGER NOT NULL,
			sha256      TEXT NOT NULL,
			state       TEXT NOT NULL DEFAULT 'pending',
			detail      TEXT NOT NULL DEFAULT '',
			PRIMARY KEY (run_version, path)
		);
		CREATE INDEX IF NOT EXISTS idx_legacy_ticket_recovery_sources_state
			ON legacy_ticket_recovery_sources(run_version, state);
		CREATE TABLE IF NOT EXISTS legacy_ticket_recovery_items (
			fingerprint              TEXT PRIMARY KEY,
			run_version              INTEGER NOT NULL,
			source_kind              TEXT NOT NULL,
			source_key               TEXT NOT NULL,
			ticket_id                TEXT NOT NULL DEFAULT '',
			recovered_local_identity TEXT NOT NULL DEFAULT '',
			result                   TEXT NOT NULL,
			detail                   TEXT NOT NULL DEFAULT '',
			created_at               TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_legacy_ticket_recovery_items_ticket
			ON legacy_ticket_recovery_items(ticket_id, fingerprint);
		CREATE TABLE IF NOT EXISTS legacy_ticket_seed_links (
			ticket_id               TEXT PRIMARY KEY,
			seed_id                 TEXT NOT NULL UNIQUE,
			source_kind             TEXT NOT NULL,
			evidence_fingerprint    TEXT NOT NULL,
			original_terminal_state TEXT NOT NULL,
			created_at              TEXT NOT NULL
		);
	";

pub(super) const MIGRATION_127_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS session_pull_requests (
			session_id        TEXT NOT NULL,
			pr_id             TEXT NOT NULL,
			repository        TEXT NOT NULL,
			number            INTEGER NOT NULL,
			url               TEXT NOT NULL,
			created_at        TEXT NOT NULL,
			title             TEXT NOT NULL DEFAULT '',
			draft             INTEGER NOT NULL DEFAULT 0,
			state             TEXT NOT NULL DEFAULT 'open',
			ci_status         TEXT NOT NULL DEFAULT '',
			review_status     TEXT NOT NULL DEFAULT '',
			mergeable_state   TEXT NOT NULL DEFAULT '',
			head_sha          TEXT NOT NULL DEFAULT '',
			head_branch       TEXT NOT NULL DEFAULT '',
			status_fetched_at TEXT NOT NULL DEFAULT '',
			last_activity_at  TEXT NOT NULL DEFAULT '',
			PRIMARY KEY (session_id, pr_id)
		);
		CREATE INDEX IF NOT EXISTS idx_session_pull_requests_session
			ON session_pull_requests(session_id, created_at DESC);
	";

pub(super) const MIGRATION_129_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS session_exit_screens (
			session_id  TEXT PRIMARY KEY,
			text        TEXT NOT NULL DEFAULT '',
			cols        INTEGER NOT NULL DEFAULT 0,
			rows        INTEGER NOT NULL DEFAULT 0,
			exit_code   INTEGER NOT NULL DEFAULT 0,
			exit_signal TEXT NOT NULL DEFAULT '',
			exited_at   TEXT NOT NULL
		);
	";

pub(super) const MIGRATION_130_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS session_teardown_tombstones (
			session_id        TEXT PRIMARY KEY,
			requested_at      TEXT NOT NULL,
			driver_plugin_name TEXT NOT NULL DEFAULT '',
			driver_run_id      TEXT NOT NULL DEFAULT '',
			driver_report_seq  INTEGER NOT NULL DEFAULT 0
		);
		INSERT OR IGNORE INTO session_teardown_tombstones (session_id, requested_at)
			SELECT id, closed_intentionally_at FROM sessions WHERE closed_intentionally_at <> '';
	";

pub(super) const MIGRATION_132_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS peer_messages (
			id                TEXT PRIMARY KEY,
			sender_session_id TEXT NOT NULL,
			body              TEXT NOT NULL,
			created_at        TEXT NOT NULL
		);
		CREATE TABLE IF NOT EXISTS agent_mailbox_items (
			id                   TEXT PRIMARY KEY,
			recipient_session_id TEXT NOT NULL,
			kind                 TEXT NOT NULL,
			source_id            TEXT NOT NULL DEFAULT '',
			coalesce_key         TEXT NOT NULL DEFAULT '',
			hint                 TEXT NOT NULL DEFAULT '',
			prompt               TEXT NOT NULL DEFAULT '',
			created_at           TEXT NOT NULL,
			notified_at          TEXT NOT NULL DEFAULT '',
			read_at              TEXT NOT NULL DEFAULT '',
			CHECK (read_at = '' OR notified_at != '')
		);

		INSERT INTO peer_messages (id, sender_session_id, body, created_at)
		SELECT m.id, m.sender_session_id, m.content, m.created_at
		FROM agent_messages m
		LEFT JOIN garden_seed_bells b ON b.message_id = m.id
		WHERE b.message_id IS NULL AND m.sender_session_id != '';

		INSERT INTO agent_mailbox_items
			(id, recipient_session_id, kind, source_id, coalesce_key, hint, prompt,
			 created_at, notified_at, read_at)
		SELECT m.id, m.target_session_id, 'garden_seed', b.seed_id, b.seed_id,
		       b.event_kind, '', m.created_at, m.delivered_at, ''
		FROM garden_seed_bells b
		JOIN agent_messages m ON m.id = b.message_id;

		INSERT INTO agent_mailbox_items
			(id, recipient_session_id, kind, source_id, coalesce_key, hint, prompt,
			 created_at, notified_at, read_at)
		SELECT m.id, m.target_session_id, 'peer_message', m.id, '', '', '',
		       m.created_at, m.delivered_at, m.delivered_at
		FROM agent_messages m
		LEFT JOIN garden_seed_bells b ON b.message_id = m.id
		WHERE b.message_id IS NULL AND m.sender_session_id != '';

		INSERT INTO agent_mailbox_items
			(id, recipient_session_id, kind, source_id, coalesce_key, hint, prompt,
			 created_at, notified_at, read_at)
		SELECT m.id, m.target_session_id, 'maintenance_prompt', '', '', '', m.content,
		       m.created_at, m.delivered_at, m.delivered_at
		FROM agent_messages m
		LEFT JOIN garden_seed_bells b ON b.message_id = m.id
		WHERE b.message_id IS NULL AND m.sender_session_id = '';

		CREATE INDEX IF NOT EXISTS idx_agent_mailbox_recipient_queued
			ON agent_mailbox_items(recipient_session_id, notified_at, created_at, id);
		CREATE INDEX IF NOT EXISTS idx_agent_mailbox_source
			ON agent_mailbox_items(kind, source_id, recipient_session_id);
		CREATE UNIQUE INDEX IF NOT EXISTS idx_agent_mailbox_unread_coalesce
			ON agent_mailbox_items(recipient_session_id, kind, coalesce_key)
			WHERE coalesce_key != '' AND read_at = '';
		CREATE INDEX IF NOT EXISTS idx_peer_messages_sender_created
			ON peer_messages(sender_session_id, created_at);

		DROP TABLE garden_seed_bells;
		DROP TABLE agent_messages;
	";

pub(super) const MIGRATION_133_SQL: &str = r"
		DROP INDEX IF EXISTS idx_agent_mailbox_recipient_queued;
		CREATE INDEX IF NOT EXISTS idx_agent_mailbox_recipient_unread
			ON agent_mailbox_items(recipient_session_id, created_at, id)
			WHERE read_at = '';
	";

pub(super) const MIGRATION_134_SQL: &str = r"
		DROP TABLE IF EXISTS workspace_keeper_compact_backups;
		DROP TABLE IF EXISTS workspace_context_janitor_backups;
		DROP TABLE IF EXISTS workspace_contexts;
		DELETE FROM settings WHERE key IN (
			'workspace_keeper_compact', 'workspace_context_janitor',
			'notebook.summarize_session', 'notebook.summarize_session.enabled',
			'notebook.narrate_workspace', 'notebook.narrate_workspace.enabled',
			'notebook.tasks_enabled', 'notebook.cron.frequency', 'notebook.cron.timezone',
			'notebook.dreaming.frequency', 'notebook.dreaming.timezone', 'notebook.dreaming.enabled'
		);
		DELETE FROM jobs WHERE kind IN ('compact_context', 'summarize_session', 'narrate_workspace', 'notebook_cron');
		DELETE FROM tasks WHERE kind IN ('compact_context', 'summarize_session', 'narrate_workspace', 'notebook_cron');
	";

pub(super) const MIGRATION_136_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS worktree_sweep_log (
			id          TEXT PRIMARY KEY,
			path        TEXT NOT NULL,
			main_repo   TEXT NOT NULL,
			branch      TEXT NOT NULL DEFAULT '',
			action      TEXT NOT NULL,
			reason      TEXT NOT NULL DEFAULT '',
			at          TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_worktree_sweep_log_at
			ON worktree_sweep_log(at DESC, id DESC);

		CREATE TABLE IF NOT EXISTS repo_integration_branches (
			main_repo   TEXT PRIMARY KEY,
			branch      TEXT NOT NULL,
			source      TEXT NOT NULL,
			resolved_at TEXT NOT NULL
		);

		CREATE TABLE IF NOT EXISTS repo_merged_branches (
			main_repo   TEXT NOT NULL,
			branch      TEXT NOT NULL,
			merged_at   TEXT NOT NULL DEFAULT '',
			number      INTEGER NOT NULL DEFAULT 0,
			url         TEXT NOT NULL DEFAULT '',
			head_sha    TEXT NOT NULL DEFAULT '',
			observed_at TEXT NOT NULL,
			PRIMARY KEY (main_repo, branch)
		);
	";

pub(super) const MIGRATION_138_SQL: &str = r"CREATE TABLE IF NOT EXISTS delegation_preferences (id INTEGER PRIMARY KEY CHECK (id = 1), config TEXT NOT NULL);";

pub(super) const MIGRATION_149_SQL: &str = r"CREATE INDEX IF NOT EXISTS idx_delegation_operations_session ON delegation_operations(session_id)";

pub(super) const MIGRATION_158_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS profiles (
			id TEXT PRIMARY KEY,
			name TEXT NOT NULL,
			current_desktop_id TEXT NOT NULL DEFAULT '',
			last_used_at TEXT NOT NULL DEFAULT '',
			revision INTEGER NOT NULL DEFAULT 1,
			created_at TEXT NOT NULL,
			deleted_at TEXT NOT NULL DEFAULT ''
		);
		CREATE UNIQUE INDEX IF NOT EXISTS idx_profiles_live_name ON profiles(name) WHERE deleted_at = '';
		CREATE TABLE IF NOT EXISTS desktops (
			id TEXT PRIMARY KEY,
			profile_id TEXT NOT NULL,
			name TEXT NOT NULL DEFAULT '',
			order_key TEXT NOT NULL,
			tree_json TEXT NOT NULL DEFAULT '',
			active_pane_id TEXT NOT NULL DEFAULT '',
			revision INTEGER NOT NULL DEFAULT 1,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_desktops_profile ON desktops(profile_id, order_key);
		CREATE TABLE IF NOT EXISTS desktop_panes (
			pane_id TEXT PRIMARY KEY,
			desktop_id TEXT NOT NULL,
			kind TEXT NOT NULL,
			session_id TEXT NOT NULL UNIQUE,
			title TEXT NOT NULL DEFAULT '',
			status TEXT NOT NULL DEFAULT 'ready',
			error TEXT NOT NULL DEFAULT '',
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_desktop_panes_desktop ON desktop_panes(desktop_id);
		CREATE TABLE IF NOT EXISTS profile_migration (
			id INTEGER PRIMARY KEY CHECK (id = 1),
			schema_version INTEGER NOT NULL,
			phase TEXT NOT NULL,
			revision INTEGER NOT NULL DEFAULT 1,
			imported_groups TEXT NOT NULL DEFAULT '',
			draft TEXT NOT NULL DEFAULT ''
		);
	";

pub(super) const MIGRATION_160_SQL: &str = r"
		CREATE TABLE IF NOT EXISTS crew_profiles (
			member_id TEXT PRIMARY KEY,
			profile_id TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_crew_profiles_profile ON crew_profiles(profile_id);
	";

pub(super) const MIGRATION_161_SQL: &str = r"
		UPDATE profiles SET chief_session_id = (
			SELECT r.session_id FROM instance_roles r WHERE r.role = 'chief_of_staff'
		)
		WHERE id = (
			SELECT s.profile_id FROM sessions s JOIN instance_roles r ON r.session_id = s.id
			WHERE r.role = 'chief_of_staff' AND s.profile_id != ''
		);
		DROP TABLE IF EXISTS instance_roles;
	";

pub(super) const MIGRATION_162_SQL: &str = r"
		DROP INDEX IF EXISTS idx_sessions_workspace_id;
		DROP TABLE IF EXISTS workspace_layout_panes;
		DROP TABLE IF EXISTS workspace_layouts;
		DROP TABLE IF EXISTS workspaces;
	";

pub(super) const MIGRATION_164_SQL: &str = r"
 CREATE TABLE IF NOT EXISTS kept_conversations (
 resume_id TEXT NOT NULL, agent TEXT NOT NULL,
 source_path TEXT NOT NULL, bytes INTEGER NOT NULL, stored_bytes INTEGER NOT NULL,
 copied_at TEXT NOT NULL, released_at TEXT NOT NULL DEFAULT '', deleted_at TEXT NOT NULL DEFAULT '',
 PRIMARY KEY (agent, resume_id)
 );
 ";

pub(super) const MIGRATION_166_SQL: &str = r"
 CREATE TABLE IF NOT EXISTS kept_conversation_pins (
 agent TEXT NOT NULL, resume_id TEXT NOT NULL, session_id TEXT NOT NULL, pinned_at TEXT NOT NULL,
 PRIMARY KEY (agent, resume_id)
 );
 ";

pub(super) const MIGRATION_167_SQL: &str = r"
 CREATE TABLE IF NOT EXISTS launch_desktops (
 kind TEXT NOT NULL CHECK(kind IN ('automation', 'crew')), item_id TEXT NOT NULL,
 desktop_id TEXT NOT NULL, confirmed INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY (kind, item_id)
 );
 CREATE INDEX IF NOT EXISTS launch_desktops_desktop ON launch_desktops(desktop_id);
 CREATE TRIGGER IF NOT EXISTS remember_session_desktop AFTER INSERT ON desktop_panes WHEN NEW.session_id != ''
 BEGIN UPDATE sessions SET last_desktop_id = NEW.desktop_id WHERE id = NEW.session_id; END;
 CREATE TRIGGER IF NOT EXISTS launch_automation_deleted AFTER UPDATE OF deleted_at ON automation_definitions WHEN NEW.deleted_at != ''
 BEGIN DELETE FROM launch_desktops WHERE kind = 'automation' AND item_id = NEW.id; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_setting_insert AFTER INSERT ON launch_desktops
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_setting_update AFTER UPDATE ON launch_desktops
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_setting_delete AFTER DELETE ON launch_desktops
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_definition_insert AFTER INSERT ON automation_definitions
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_definition_update AFTER UPDATE OF name, profile_id, deleted_at ON automation_definitions
 WHEN OLD.name != NEW.name OR OLD.profile_id != NEW.profile_id OR OLD.deleted_at != NEW.deleted_at
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_crew_insert AFTER INSERT ON crew_profiles
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER IF NOT EXISTS launch_review_crew_profile AFTER UPDATE ON crew_profiles WHEN OLD.profile_id != NEW.profile_id
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 ";

pub(super) const MIGRATION_168_SQL: &str = r"
 CREATE TABLE inbox_items (
 id TEXT PRIMARY KEY, address TEXT NOT NULL, kind TEXT NOT NULL,
 source_id TEXT NOT NULL DEFAULT '', coalesce_key TEXT NOT NULL DEFAULT '',
 hint TEXT NOT NULL DEFAULT '', text TEXT NOT NULL DEFAULT '', bell_name TEXT NOT NULL DEFAULT '',
 created_at TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, attempted_at TEXT NOT NULL DEFAULT '',
 notified_at TEXT NOT NULL DEFAULT '', read_at TEXT NOT NULL DEFAULT '', read_by TEXT NOT NULL DEFAULT '',
 CHECK(read_at = '' OR notified_at != ''));
 INSERT INTO inbox_items (id,address,kind,source_id,coalesce_key,hint,text,bell_name,created_at,
 attempts,attempted_at,notified_at,read_at,read_by)
 SELECT id,'session:' || recipient_session_id,kind,source_id,coalesce_key,hint,prompt,bell_name,created_at,
 CASE WHEN read_at = '' AND notified_at != '' THEN 1 ELSE 0 END,
 CASE WHEN read_at = '' AND notified_at != '' THEN notified_at ELSE '' END,
 notified_at,read_at,CASE WHEN read_at != '' THEN recipient_session_id ELSE '' END FROM agent_mailbox_items;
 DROP TABLE agent_mailbox_items;
 CREATE INDEX idx_inbox_unread ON inbox_items(address,created_at,id) WHERE read_at = '';
 CREATE INDEX idx_inbox_source ON inbox_items(kind,source_id,address);
 CREATE TABLE inbox_delivery (address TEXT PRIMARY KEY, outstanding_at TEXT NOT NULL);
 INSERT INTO inbox_delivery SELECT address,MAX(attempted_at) FROM inbox_items i
 WHERE read_at='' AND attempted_at!='' GROUP BY address
 HAVING MAX(attempted_at)>COALESCE((SELECT MAX(read_at) FROM inbox_items r WHERE r.address=i.address),'');
 CREATE UNIQUE INDEX idx_inbox_unread_key ON inbox_items(address,kind,coalesce_key)
 WHERE coalesce_key != '' AND read_at = '';
 ALTER TABLE pull_request_watches RENAME TO old_pull_request_watches;
 CREATE TABLE pull_request_watches (
 address TEXT NOT NULL, session_id TEXT NOT NULL, pr_id TEXT NOT NULL, mode TEXT NOT NULL,
 reviewer TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL, cursor_json TEXT NOT NULL DEFAULT '{}',
 last_success_at TEXT NOT NULL DEFAULT '',last_error TEXT NOT NULL DEFAULT '',feedback_error TEXT NOT NULL DEFAULT '',
 outage_active INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(address,pr_id));
 INSERT INTO pull_request_watches SELECT 'session:' || session_id,* FROM old_pull_request_watches;
 DROP TABLE old_pull_request_watches;
 CREATE INDEX idx_pull_request_watches_pr ON pull_request_watches(pr_id,address);
 DROP TABLE IF EXISTS automation_ticket_occurrence_events;
 DROP TABLE IF EXISTS legacy_ticket_recovery_items;
 DROP TABLE IF EXISTS legacy_ticket_recovery_runs;
 DROP TABLE IF EXISTS legacy_ticket_recovery_sources;
 DROP TABLE IF EXISTS legacy_ticket_seed_links;
 DROP TABLE IF EXISTS ticket_activity;
 DROP TABLE IF EXISTS ticket_attachments;
 DROP TABLE IF EXISTS ticket_delivery_attention;
 DROP TABLE IF EXISTS ticket_event_cursors;
 DROP TABLE IF EXISTS ticket_events;
 DROP TABLE IF EXISTS ticket_role_owners;
 DROP TABLE IF EXISTS ticket_subscriptions;
 DROP VIEW IF EXISTS ticket_participants;
 DROP TABLE IF EXISTS tickets;
 DELETE FROM jobs WHERE kind IN ('reconcile','recover_legacy_closed_work');
 DELETE FROM tasks WHERE kind IN ('reconcile','recover_legacy_closed_work');
 ALTER TABLE presentations ADD COLUMN address TEXT NOT NULL DEFAULT '';
 UPDATE presentations SET address = 'session:' || session_id;
";

pub(super) const MIGRATION_169_SQL: &str = r"
 ALTER TABLE sessions ADD COLUMN succeeds TEXT NOT NULL DEFAULT '';
 CREATE INDEX idx_sessions_succeeds ON sessions(succeeds) WHERE succeeds != '';
";

pub(super) const MIGRATION_170_SQL: &str = r"
 CREATE TABLE desktop_panes_several (
 pane_id TEXT PRIMARY KEY, desktop_id TEXT NOT NULL, kind TEXT NOT NULL, session_id TEXT NOT NULL,
 title TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'ready', error TEXT NOT NULL DEFAULT '',
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL, runtime_id TEXT NOT NULL DEFAULT ''
 );
 INSERT INTO desktop_panes_several (pane_id, desktop_id, kind, session_id, title, status, error, created_at, updated_at, runtime_id)
 SELECT pane_id, desktop_id, kind, session_id, title, status, error, created_at, updated_at, runtime_id FROM desktop_panes;
 DROP TABLE desktop_panes;
 ALTER TABLE desktop_panes_several RENAME TO desktop_panes;
 CREATE INDEX idx_desktop_panes_desktop ON desktop_panes(desktop_id);
 CREATE INDEX idx_desktop_panes_session ON desktop_panes(session_id, created_at);
 CREATE TRIGGER remember_session_desktop AFTER INSERT ON desktop_panes WHEN NEW.session_id != ''
 BEGIN UPDATE sessions SET last_desktop_id = (SELECT desktop_id FROM desktop_panes WHERE session_id = NEW.session_id
 ORDER BY created_at DESC, pane_id DESC LIMIT 1) WHERE id = NEW.session_id; END;
 CREATE TRIGGER remember_remaining_session_desktop AFTER DELETE ON desktop_panes
 WHEN OLD.session_id != '' AND EXISTS (SELECT 1 FROM desktop_panes WHERE session_id = OLD.session_id)
 BEGIN UPDATE sessions SET last_desktop_id = (SELECT desktop_id FROM desktop_panes WHERE session_id = OLD.session_id
 ORDER BY created_at DESC, pane_id DESC LIMIT 1) WHERE id = OLD.session_id; END;
";

pub(super) fn apply_migration_100(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "notifications",
        &[("severity", "TEXT NOT NULL DEFAULT 'info'")],
    )
}

pub(super) fn apply_migration_106(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "sessions",
        &[("session_cost_json", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_107(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "ticket_delivery_attention",
        &[("delivered_through_seq", "INTEGER NOT NULL DEFAULT 0")],
    )
}

pub(super) fn apply_migration_110(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "automode_denials",
        &[("rule", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_114(conn: &Connection) -> Result<()> {
    for (single, list) in [
        ("classifier_model", "classifier_models"),
        ("escalation_model", "escalation_models"),
    ] {
        add_missing_columns(
            conn,
            "automode_config",
            &[(list, "TEXT NOT NULL DEFAULT '[]'")],
        )?;
        if !column_exists(conn, "automode_config", single)? {
            continue;
        }
        conn.execute_batch(&format!(
            "UPDATE automode_config SET {list} = json_array({single}) WHERE {single} != '' AND ({list} = '' OR {list} = '[]')"
        ))?;
        conn.execute_batch(&format!("ALTER TABLE automode_config DROP COLUMN {single}"))?;
    }
    Ok(())
}

pub(super) fn apply_migration_119(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "automation_review_request_edges",
        &[("baseline_cycle", "INTEGER NOT NULL DEFAULT 0")],
    )
}

pub(super) fn apply_migration_121(conn: &Connection) -> Result<()> {
    add_missing_columns(conn, "sessions", &[("last_model_request_at", "TEXT")])?;
    conn.execute_batch(
        "UPDATE sessions SET last_model_request_at = state_updated_at
		WHERE last_model_request_at IS NULL OR last_model_request_at = ''",
    )?;
    Ok(())
}

pub(super) fn apply_migration_123(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "sessions",
        &[("transcript_path", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_124(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "automode_config",
        &[("models", "TEXT NOT NULL DEFAULT '[]'")],
    )?;
    if !column_exists(conn, "automode_config", "classifier_models")? {
        return Ok(());
    }
    let lists = scan::first_row(
        conn,
        "SELECT classifier_models, escalation_models FROM automode_config WHERE id = 1",
        [],
        |row| Ok([scan::text(row, 0)?, scan::text(row, 1)?]),
    )?;
    let chosen = a_model_was_ever_promoted(conn)?;
    if let Some(lists) = lists.filter(|_| chosen) {
        let folded = fold_model_lists(&lists)?;
        if !folded.is_empty() {
            let encoded = golang::json(&folded).map_err(|err| Error::new(err.to_string()))?;
            conn.execute(
                "UPDATE automode_config SET models = ? WHERE id = 1 AND (models = '' OR models = '[]')",
                [encoded],
            )?;
        }
    }
    for column in ["classifier_models", "escalation_models"] {
        conn.execute_batch(&format!("ALTER TABLE automode_config DROP COLUMN {column}"))?;
    }
    Ok(())
}

fn a_model_was_ever_promoted(conn: &Connection) -> Result<bool> {
    if !table_exists(conn, "automode_proposals")? {
        return Ok(false);
    }
    let count = scan::one_row(
        conn,
        "SELECT COUNT(*) FROM automode_proposals WHERE kind = ? AND state = ?",
        ["model", automode::STATE_PROMOTED],
        |row| scan::int(row, 0),
    )?;
    Ok(count > 0)
}

fn fold_model_lists(lists: &[Text]) -> Result<Vec<String>> {
    let mut folded = Vec::new();
    let mut seen = HashSet::new();
    for raw in lists.iter().filter(|raw| !raw.is_empty()) {
        let entries = go_json::unmarshal_strings(&raw.0).map_err(|err| {
            Error::new(format!(
                "automode_config model list {}: {err}",
                go_json::quote_bytes(&raw.0)
            ))
        })?;
        for entry in entries.unwrap_or_default() {
            let entry = entry.trim();
            if !entry.is_empty() && seen.insert(entry.to_string()) {
                folded.push(entry.to_string());
            }
        }
    }
    Ok(folded)
}

pub(super) fn apply_migration_125(conn: &Connection) -> Result<()> {
    if !column_exists(conn, "automode_config", "environment")? {
        return Ok(());
    }
    let found = scan::first_row(
        conn,
        "SELECT environment FROM automode_config WHERE id = 1",
        [],
        |row| scan::text(row, 0),
    )?;
    let Some(raw) = found else {
        return Ok(());
    };
    let blank = golang::tolerant_text(&raw.0).trim().is_empty();
    let raw: &[u8] = if blank { b"[]" } else { &raw.0 };
    let Ok(lines) = go_json::unmarshal_strings(raw) else {
        return Ok(());
    };
    let notes = lines.unwrap_or_default().into_iter();
    let environment = automode::Environment {
        notes: notes.filter(|line| !line.trim().is_empty()).collect(),
        ..automode::Environment::default()
    };
    let encoded = golang::json(&environment).map_err(|err| Error::new(err.to_string()))?;
    conn.execute(
        "UPDATE automode_config SET environment = ? WHERE id = 1",
        [encoded],
    )?;
    Ok(())
}

pub(super) fn apply_migration_126(conn: &Connection) -> Result<()> {
    let found = scan::first_row(
        conn,
        "SELECT id FROM document_collections WHERE namespace = ? AND collection = ?",
        [garden::NAMESPACE, garden::COLLECTION_SEEDS],
        |row| scan::int64(row, 0),
    )?;
    let Some(collection) = found else {
        return Ok(());
    };
    let table = table_name(collection);
    let updates = reslugged(conn, &table)?;
    let stamp = golang::sortable(now());
    for (id, body) in updates {
        conn.execute(
            &format!("UPDATE {table} SET body = ?, rev = rev + 1, updated_at = ? WHERE id = ?"),
            params![body, stamp, id],
        )?;
    }
    Ok(())
}

fn reslugged(conn: &Connection, table: &str) -> Result<Vec<(Text, Text)>> {
    let mut statement = conn.prepare(&format!("SELECT id, body FROM {table}"))?;
    let mut rows = statement.query([])?;
    let mut updates = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        let id = scan::text(row, 0)?;
        let raw = scan::text(row, 1)?;
        let target = Target::of("");
        let Ok(members) = go_json::valid(&raw.0).and_then(|value| target.raw_fields(value)) else {
            continue;
        };
        let is_nil = members.is_none();
        let mut body = members.unwrap_or_default();
        let member = |name: &str| {
            let raw = body.get(name)?;
            target.string(go_json::valid(raw).ok()?).ok()?
        };
        let title = member("title").unwrap_or_default();
        let slug = member("step_slug").unwrap_or_default();
        let wanted = legacy_migration_policy::legacy_garden_step_slug(&title);
        if wanted == slug {
            continue;
        }
        if is_nil {
            return Err(Error::new("assignment to entry in nil map"));
        }
        let encoded = go_json::write_string(&wanted);
        body.insert("step_slug".to_string(), encoded.into_bytes());
        updates.push((id, Text(go_json::object(&body))));
    }
    Ok(updates)
}

pub(super) fn apply_migration_128(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "session_pull_requests",
        &[("status_checked_at", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_131(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "sessions",
        &[
            ("agent_driver_plugin_name", "TEXT NOT NULL DEFAULT ''"),
            ("agent_driver_run_id", "TEXT NOT NULL DEFAULT ''"),
            ("agent_driver_report_seq", "INTEGER NOT NULL DEFAULT 0"),
        ],
    )
}

pub(super) fn apply_migration_132(conn: &Connection) -> Result<()> {
    let mailbox_exists = table_exists(conn, "agent_mailbox_items")?;
    let legacy_exists = table_exists(conn, "agent_messages")?;
    if mailbox_exists && !legacy_exists {
        return Ok(());
    }
    if !legacy_exists {
        return Err(Error::new(
            "neither agent_messages nor the migrated agent_mailbox_items table exists",
        ));
    }
    Ok(conn.execute_batch(MIGRATION_132_SQL)?)
}

pub(super) fn apply_migration_135(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "sessions",
        &[
            ("closed_at", "TEXT NOT NULL DEFAULT ''"),
            ("closed_by", "TEXT NOT NULL DEFAULT ''"),
            ("close_reason", "TEXT NOT NULL DEFAULT ''"),
        ],
    )?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_sessions_closed_at ON sessions(closed_at, id)",
    )?;
    Ok(())
}

pub(super) fn apply_migration_136(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "worktrees",
        &[
            ("origin", "TEXT NOT NULL DEFAULT ''"),
            ("pinned_at", "TEXT NOT NULL DEFAULT ''"),
            ("observed_at", "TEXT NOT NULL DEFAULT ''"),
            ("head_sha", "TEXT NOT NULL DEFAULT ''"),
            ("detached", "INTEGER NOT NULL DEFAULT 0"),
            ("dirty", "INTEGER NOT NULL DEFAULT 0"),
            ("dirty_files", "INTEGER NOT NULL DEFAULT 0"),
            ("stashes", "INTEGER NOT NULL DEFAULT 0"),
            ("unpushed", "INTEGER NOT NULL DEFAULT 0"),
            ("merged_signal", "TEXT NOT NULL DEFAULT ''"),
            ("prunable", "INTEGER NOT NULL DEFAULT 0"),
            ("last_activity_at", "TEXT NOT NULL DEFAULT ''"),
            ("sweep_status", "TEXT NOT NULL DEFAULT ''"),
            ("sweep_reason", "TEXT NOT NULL DEFAULT ''"),
            ("sweep_at", "TEXT NOT NULL DEFAULT ''"),
            ("refresh_error", "TEXT NOT NULL DEFAULT ''"),
        ],
    )?;
    Ok(conn.execute_batch(MIGRATION_136_SQL)?)
}

pub(super) fn apply_migration_137(conn: &Connection) -> Result<()> {
    if !column_exists(conn, "sessions", "repository")? {
        conn.execute_batch("ALTER TABLE sessions ADD COLUMN repository TEXT NOT NULL DEFAULT ''")?;
        if column_exists(conn, "sessions", "main_repo")? {
            conn.execute_batch(
                "UPDATE sessions SET repository = main_repo WHERE repository = '' AND main_repo IS NOT NULL",
            )?;
        }
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_sessions_repository ON sessions(repository)",
    )?;
    Ok(())
}

pub(super) fn apply_migration_138(conn: &Connection) -> Result<()> {
    conn.execute_batch(MIGRATION_138_SQL)?;
    add_missing_columns(
        conn,
        "delegation_operations",
        &[("resolved_preferences", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_140(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "automode_config")? {
        return Ok(());
    }
    let approval = format!("TEXT NOT NULL DEFAULT '{}'", automode::POLICY_ON_REQUEST);
    let sandbox = format!(
        "TEXT NOT NULL DEFAULT '{}'",
        automode::SANDBOX_WORKSPACE_WRITE
    );
    add_missing_columns(
        conn,
        "automode_config",
        &[
            ("approval_policy", approval.as_str()),
            ("sandbox_mode", sandbox.as_str()),
            ("rules", "TEXT NOT NULL DEFAULT '[]'"),
            ("network", "TEXT NOT NULL DEFAULT ''"),
            ("legacy_patterns", "TEXT NOT NULL DEFAULT '[]'"),
        ],
    )?;
    convert_auto_mode_globs(conn)?;
    for column in ["allow_patterns", "hard_deny", "models"] {
        if column_exists(conn, "automode_config", column)? {
            conn.execute_batch(&format!("ALTER TABLE automode_config DROP COLUMN {column}"))?;
        }
    }
    conn.execute(
        "UPDATE automode_proposals SET state = ?, resolved_at = ?
		WHERE state = ? AND kind NOT IN (?, ?)",
        params![
            automode::STATE_DISCARDED,
            golang::sortable(now()),
            automode::STATE_PENDING,
            automode::KIND_RULE,
            automode::KIND_HOST
        ],
    )?;
    Ok(())
}

const MIGRATED_FORBIDDEN_JUSTIFICATION: &str = "carried over from the old hard deny list";

fn decode_string_list(raw: &Text, field: &str) -> Result<Vec<String>> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let list = go_json::unmarshal_strings(&raw.0)
        .map_err(|err| Error::new(format!("automode config {field} is not a JSON list: {err}")))?;
    Ok(list.unwrap_or_default())
}

fn convert_auto_mode_globs(conn: &Connection) -> Result<()> {
    let has_allow = column_exists(conn, "automode_config", "allow_patterns")?;
    let has_deny = column_exists(conn, "automode_config", "hard_deny")?;
    if !has_allow && !has_deny {
        return Ok(());
    }
    let found = scan::first_row(
        conn,
        "SELECT allow_patterns, hard_deny, rules FROM automode_config WHERE id = 1",
        [],
        |row| {
            Ok((
                scan::text(row, 0)?,
                scan::text(row, 1)?,
                scan::text(row, 2)?,
            ))
        },
    )?;
    let Some((allow, deny, rules)) = found else {
        return Ok(());
    };
    let written = golang::tolerant_text(&rules.0);
    if !matches!(written.trim(), "" | "[]") {
        return Ok(());
    }
    let mut rules = Vec::new();
    let mut legacy = Vec::new();
    for (raw, decision) in [
        (allow, automode::DECISION_ALLOW),
        (deny, automode::DECISION_FORBIDDEN),
    ] {
        for glob in decode_string_list(&raw, "patterns")? {
            match automode::convert_glob(&glob, decision, MIGRATED_FORBIDDEN_JUSTIFICATION) {
                Some(rule) => rules.push(rule),
                None => legacy.push(glob),
            }
        }
    }
    let rules = automode::strip_shipped_rules(rules);
    let rules = golang::json(&rules).map_err(|err| Error::new(err.to_string()))?;
    let legacy = golang::json(&legacy).map_err(|err| Error::new(err.to_string()))?;
    conn.execute(
        "UPDATE automode_config SET rules = ?, legacy_patterns = ? WHERE id = 1",
        [rules, legacy],
    )?;
    Ok(())
}

pub(super) fn apply_migration_141(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "sessions",
        &[("agent_driver_transcript_path", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_142(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "delegation_operations",
        &[
            ("directory", "TEXT NOT NULL DEFAULT ''"),
            ("branch", "TEXT NOT NULL DEFAULT ''"),
            ("base_commit", "TEXT NOT NULL DEFAULT ''"),
            ("handoff_note_id", "TEXT NOT NULL DEFAULT ''"),
            ("failure_code", "TEXT NOT NULL DEFAULT ''"),
        ],
    )
}

pub(super) fn apply_migration_143(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "delegation_operations",
        &[
            ("handover_seed_rev", "INTEGER NOT NULL DEFAULT 0"),
            ("handover_tender_session", "TEXT NOT NULL DEFAULT ''"),
            ("handover_tender_member", "TEXT NOT NULL DEFAULT ''"),
        ],
    )
}

pub(super) fn apply_migration_144(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "delegation_operations",
        &[("parent_seed_id", "TEXT NOT NULL DEFAULT ''")],
    )
}

pub(super) fn apply_migration_145(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "automation_runs")? {
        return Ok(());
    }
    for (table, column) in [
        ("automation_runs", "seed_id"),
        ("automation_continuity_bindings", "seed_id"),
        ("automation_continuity_bindings", "origin_run_id"),
    ] {
        add_missing_columns(conn, table, &[(column, "TEXT NOT NULL DEFAULT ''")])?;
    }
    conn.execute_batch(
        "
		CREATE INDEX IF NOT EXISTS idx_automation_runs_seed_created
			ON automation_runs(seed_id,created_at DESC,id DESC) WHERE seed_id<>'';
		CREATE INDEX IF NOT EXISTS idx_automation_bindings_seed_active
			ON automation_continuity_bindings(definition_id,seed_id) WHERE status='active' AND seed_id<>'';
	",
    )?;
    let dispatches = collection_id(conn, garden::NAMESPACE, garden::COLLECTION_DISPATCHES)?;
    if let Some(dispatches) = dispatches {
        let table = table_name(dispatches);
        conn.execute_batch(&format!(
            "UPDATE automation_runs SET seed_id=COALESCE((SELECT json_extract(body,'$.crown') FROM {table} WHERE id=automation_runs.session_id),'') WHERE seed_id=''"
        ))?;
        conn.execute_batch(&format!(
            "UPDATE automation_continuity_bindings SET seed_id=COALESCE((SELECT json_extract(body,'$.crown') FROM {table} WHERE id=automation_continuity_bindings.session_id),'') WHERE seed_id=''"
        ))?;
    }
    conn.execute_batch(
        "
		UPDATE automation_continuity_bindings AS binding
		SET origin_run_id=COALESCE(
			(SELECT COALESCE(ticket.automation_run_id,'') FROM tickets AS ticket WHERE ticket.id=binding.ticket_id),
			(SELECT run.id FROM automation_runs AS run WHERE run.ticket_id=binding.ticket_id ORDER BY run.created_at,run.id LIMIT 1),
			''
		)
		WHERE origin_run_id=''
	",
    )?;
    conn.execute_batch(
        "
		UPDATE automation_runs AS run
		SET seed_id=COALESCE((
			SELECT binding.seed_id FROM automation_continuity_bindings AS binding
			WHERE binding.ticket_id=run.ticket_id AND binding.seed_id<>''
			ORDER BY binding.created_at LIMIT 1
		),'')
		WHERE seed_id=''
	",
    )?;
    let mut bindings = Vec::new();
    let mut statement = conn.prepare(
        "SELECT id,ticket_id FROM automation_continuity_bindings WHERE seed_id='' ORDER BY created_at,id",
    )?;
    let mut rows = statement.query([])?;
    while let Ok(Some(row)) = rows.next() {
        bindings.push((scan::text(row, 0)?, scan::text(row, 1)?));
    }
    for (id, ticket_id) in bindings {
        let seed_id = mint_automation_migration_seed_id(conn)?;
        conn.execute(
            "UPDATE automation_continuity_bindings SET seed_id=? WHERE id=?",
            params![seed_id, id],
        )?;
        conn.execute(
            "UPDATE automation_runs SET seed_id=? WHERE seed_id='' AND ticket_id=?",
            params![seed_id, ticket_id],
        )?;
    }
    let mut run_ids = Vec::new();
    let mut statement =
        conn.prepare("SELECT id FROM automation_runs WHERE seed_id='' ORDER BY created_at,id")?;
    let mut rows = statement.query([])?;
    while let Ok(Some(row)) = rows.next() {
        run_ids.push(scan::text(row, 0)?);
    }
    for run_id in run_ids {
        let seed_id = mint_automation_migration_seed_id(conn)?;
        conn.execute(
            "UPDATE automation_runs SET seed_id=? WHERE id=?",
            params![seed_id, run_id],
        )?;
    }
    Ok(())
}

fn mint_automation_migration_seed_id(conn: &Connection) -> Result<String> {
    for _ in 0..10 {
        let seed_id = garden::new_id();
        let used = scan::one_row(
            conn,
            "SELECT EXISTS(
			SELECT 1 FROM automation_runs WHERE seed_id=?
			UNION ALL SELECT 1 FROM automation_continuity_bindings WHERE seed_id=?
		)",
            [&seed_id, &seed_id],
            |row| scan::int(row, 0),
        )?;
        if used != 0 {
            continue;
        }
        let Some(seeds) = collection_id(conn, garden::NAMESPACE, garden::COLLECTION_SEEDS)? else {
            return Ok(seed_id);
        };
        let planted = scan::one_row(
            conn,
            &format!(
                "SELECT EXISTS(SELECT 1 FROM {} WHERE id=?)",
                table_name(seeds)
            ),
            [&seed_id],
            |row| scan::int(row, 0),
        )?;
        if planted == 0 {
            return Ok(seed_id);
        }
    }
    Err(Error::new("could not mint an unused automation seed id"))
}

pub(super) fn apply_migration_146(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "automode_config",
        &[("guardian", "TEXT NOT NULL DEFAULT '{}'")],
    )
}

pub(super) fn apply_migration_147(conn: &Connection) -> Result<()> {
    for (table, column) in [
        ("jobs", "last_diagnostic"),
        ("notifications", "trigger"),
        ("notifications", "impact"),
        ("notifications", "cause"),
        ("notifications", "diagnostic"),
        ("notifications", "actions_json"),
    ] {
        add_missing_columns(conn, table, &[(column, "TEXT NOT NULL DEFAULT ''")])?;
    }
    Ok(())
}

pub(super) fn apply_migration_148(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
		CREATE TABLE IF NOT EXISTS garden_seed_event_receipts (
			event_seq  INTEGER PRIMARY KEY,
			handled_at TEXT NOT NULL
		);
		CREATE TABLE IF NOT EXISTS garden_seed_event_sources (
			source_kind TEXT NOT NULL,
			source_id   TEXT NOT NULL,
			event_name  TEXT NOT NULL,
			event_seq   INTEGER NOT NULL UNIQUE,
			PRIMARY KEY (source_kind, source_id, event_name)
		);
		CREATE TABLE IF NOT EXISTS garden_seed_artifact_observations (
			seed_id     TEXT PRIMARY KEY,
			checksum    TEXT NOT NULL,
			event_seq   INTEGER NOT NULL UNIQUE,
			observed_at TEXT NOT NULL
		);
	",
    )?;
    add_missing_columns(
        conn,
        "agent_mailbox_items",
        &[("bell_name", "TEXT NOT NULL DEFAULT ''")],
    )?;
    conn.execute_batch(
        "
		UPDATE agent_mailbox_items
		SET bell_name = 'seed activity'
		WHERE kind = 'garden_seed' AND read_at = '' AND bell_name = ''
	",
    )?;
    Ok(())
}

pub(super) fn apply_migration_150(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
		CREATE TABLE IF NOT EXISTS pull_request_watches (
			session_id       TEXT NOT NULL,
			pr_id            TEXT NOT NULL,
			mode             TEXT NOT NULL,
			reviewer         TEXT NOT NULL DEFAULT '',
			created_at       TEXT NOT NULL,
			cursor_json      TEXT NOT NULL DEFAULT '{}',
			last_success_at  TEXT NOT NULL DEFAULT '',
			last_error       TEXT NOT NULL DEFAULT '',
			feedback_error   TEXT NOT NULL DEFAULT '',
			outage_active    INTEGER NOT NULL DEFAULT 0,
			PRIMARY KEY (session_id, pr_id)
		);
		CREATE INDEX IF NOT EXISTS idx_pull_request_watches_pr
			ON pull_request_watches(pr_id, session_id);
	",
    )?;
    add_missing_columns(
        conn,
        "session_pull_requests",
        &[
            ("readiness_state", "TEXT NOT NULL DEFAULT ''"),
            ("readiness_reason", "TEXT NOT NULL DEFAULT ''"),
            ("settling_until", "TEXT NOT NULL DEFAULT ''"),
            ("watch_health", "TEXT NOT NULL DEFAULT ''"),
            ("watch_error", "TEXT NOT NULL DEFAULT ''"),
            ("watch_last_checked_at", "TEXT NOT NULL DEFAULT ''"),
        ],
    )
}

pub(super) fn apply_migration_151(conn: &Connection) -> Result<()> {
    let has_profile = column_exists(conn, "endpoints", "profile")?;
    let has_instance = column_exists(conn, "endpoints", "instance")?;
    if has_profile && !has_instance {
        conn.execute_batch("ALTER TABLE endpoints RENAME COLUMN profile TO instance")?;
    }
    let has_profile_roles = table_exists(conn, "profile_roles")?;
    let has_instance_roles = table_exists(conn, "instance_roles")?;
    if has_profile_roles && !has_instance_roles {
        conn.execute_batch("ALTER TABLE profile_roles RENAME TO instance_roles")?;
    }
    Ok(())
}

pub(super) fn apply_migration_152(conn: &Connection, log: Log<'_>) -> Result<()> {
    migrate_session_cost_tiers(conn, 152, "", log)
}

pub(super) fn apply_migration_163(conn: &Connection, log: Log<'_>) -> Result<()> {
    migrate_session_cost_tiers(conn, 163, "gpt-6.1-sol", log)
}

fn migrate_session_cost_tiers(
    conn: &Connection,
    version: i64,
    only_model: &str,
    log: Log<'_>,
) -> Result<()> {
    let mut costs = BTreeMap::new();
    let mut statement =
        conn.prepare("SELECT id, session_cost_json FROM sessions WHERE session_cost_json != ''")?;
    let mut rows = statement.query([])?;
    while let Ok(Some(row)) = rows.next() {
        costs.insert(scan::text(row, 0)?, scan::text(row, 1)?);
    }
    for (id, raw) in costs {
        let mut state = match decode_session_cost_state(&raw.0) {
            Ok(state) => state,
            Err(err) => {
                log(format!(
                    "[store] migration {version}: skipped unreadable session cost for {id}: {err}"
                ));
                continue;
            }
        };
        if !legacy_migration_policy::rekey_legacy_long_context_observations(&mut state, only_model)
        {
            continue;
        }
        let encoded = golang::json(&state)
            .map_err(|err| Error::new(format!("encode session cost for {id}: {err}")))?;
        conn.execute(
            "UPDATE sessions SET session_cost_json = ? WHERE id = ?",
            params![encoded, id],
        )?;
    }
    Ok(())
}

pub(super) fn apply_migration_154(conn: &Connection) -> Result<()> {
    if column_exists(conn, "sessions", "launched_at")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE sessions ADD COLUMN launched_at TEXT NOT NULL DEFAULT ''")?;
    conn.execute_batch(
        "UPDATE sessions SET launched_at = state_since WHERE state = 'launching' AND closed_at = ''",
    )?;
    Ok(())
}

pub(super) fn apply_migration_155(conn: &Connection) -> Result<()> {
    let mut in_utc = BTreeMap::new();
    let mut statement = conn.prepare("SELECT id, last_seen FROM sessions WHERE last_seen <> ''")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let id = scan::text(row, 0)?;
        let last_seen = scan::text(row, 1)?;
        let Ok(at) = golang::timeparse::rfc3339(&last_seen.0) else {
            continue;
        };
        let stamp = golang::rfc3339_nano(at);
        if last_seen != stamp.as_str() {
            in_utc.insert(id, stamp);
        }
    }
    for (id, stamp) in in_utc {
        conn.execute(
            "UPDATE sessions SET last_seen = ? WHERE id = ?",
            params![stamp, id],
        )?;
    }
    Ok(())
}

pub(super) fn apply_migration_156(conn: &Connection) -> Result<()> {
    if column_exists(conn, "sessions", "todos")? {
        conn.execute_batch("ALTER TABLE sessions DROP COLUMN todos")?;
    }
    Ok(())
}

pub(super) fn apply_migration_157(conn: &Connection) -> Result<()> {
    let mut collection_ids = Vec::new();
    let mut statement =
        conn.prepare("SELECT id FROM document_collections WHERE namespace LIKE 'app/%'")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        collection_ids.push(scan::int64(row, 0)?);
    }
    for id in collection_ids {
        conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", table_name(id)))?;
    }
    for query in [
        "DELETE FROM document_collections WHERE namespace LIKE 'app/%'",
        "DELETE FROM bus_consumers WHERE name LIKE 'app:%'",
        "DELETE FROM supervised_parks WHERE child = 'runtime'",
        "DELETE FROM notifications WHERE source_kind IN ('app', 'app_runtime')",
        "DROP TABLE IF EXISTS app_reconcile_progress",
        "DROP TABLE IF EXISTS app_reconcile_requests",
        "DROP TABLE IF EXISTS app_invocations",
        "DROP TABLE IF EXISTS app_serving_steps",
        "DROP TABLE IF EXISTS app_versions",
        "DROP TABLE IF EXISTS apps",
    ] {
        conn.execute_batch(query)?;
    }
    Ok(())
}

pub(super) fn apply_migration_158(conn: &Connection) -> Result<()> {
    conn.execute_batch(MIGRATION_158_SQL)?;
    add_missing_columns(
        conn,
        "sessions",
        &[("profile_id", "TEXT NOT NULL DEFAULT ''")],
    )?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_sessions_profile_id ON sessions(profile_id)",
    )?;
    Ok(())
}

pub(super) fn apply_migration_161(conn: &Connection) -> Result<()> {
    add_missing_columns(
        conn,
        "profiles",
        &[("chief_session_id", "TEXT NOT NULL DEFAULT ''")],
    )?;
    if !table_exists(conn, "instance_roles")? {
        return Ok(());
    }
    Ok(conn.execute_batch(MIGRATION_161_SQL)?)
}

const RETIRED_WORKSPACE_COLUMNS: &[(&str, &str)] = &[
    ("sessions", "workspace_id"),
    ("sessions", "pinned_at"),
    ("chief_of_staff_dispatches", "workspace_id"),
    ("workflow_runs", "workspace_id"),
    ("delegation_operations", "workspace_id"),
    ("automation_runs", "workspace_id"),
    ("automation_runs", "pane_id"),
    ("automation_continuity_bindings", "workspace_id"),
    ("automation_continuity_bindings", "pane_id"),
];

pub(super) fn apply_migration_162(conn: &Connection) -> Result<()> {
    conn.execute_batch(MIGRATION_162_SQL)?;
    for (table, column) in RETIRED_WORKSPACE_COLUMNS {
        if column_exists(conn, table, column)? {
            conn.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {column}"))
                .context(|| format!("dropping {table}.{column}"))?;
        }
    }
    Ok(())
}

pub(super) fn apply_migration_166(conn: &Connection) -> Result<()> {
    conn.execute_batch(MIGRATION_166_SQL)?;
    add_missing_columns(
        conn,
        "kept_conversations",
        &[("deleted_by", "TEXT NOT NULL DEFAULT ''")],
    )?;
    conn.execute_batch(
        "UPDATE kept_conversations SET deleted_by='sweep' WHERE deleted_at!='' AND deleted_by=''",
    )?;
    Ok(())
}

pub(super) fn apply_migration_169(conn: &Connection) -> Result<()> {
    profile_conversion::add_pane_runtime_column(conn)?;
    Ok(conn.execute_batch(MIGRATION_169_SQL)?)
}
