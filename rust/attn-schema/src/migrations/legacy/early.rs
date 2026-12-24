//! The migrations numbered up to 99 that internal/store/sqlite.go writes in Go.

use std::str;
use std::time::SystemTime;

use attn_foundation::rankkey;
use attn_rt::docstore::{FIRST_REV, Schema, create_collection_table};
use attn_rt::golang;
use rusqlite::Connection;
use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};

use crate::documents::{FieldSpec, decode_fields, table_name};
use crate::error::{Context, Error, Result};
use crate::scan::{self, Text};
use crate::sqlite::{column_exists, table_exists};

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

fn add_missing_column(conn: &Connection, table: &str, column: &str, add: &str) -> Result<()> {
    if column_exists(conn, table, column)? {
        return Ok(());
    }
    Ok(conn.execute_batch(add)?)
}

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

    let stored = {
        let mut statement = conn.prepare("SELECT COUNT(*) FROM documents")?;
        let mut rows = statement.query([])?;
        let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        scan::int(row, 0)?
    };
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

pub(super) fn apply_migration_91(conn: &Connection) -> Result<()> {
    let mut unreadable = 0;
    for id in collection_table_ids(conn)? {
        let table = table_name(id);
        unreadable += restamp_table(conn, &table, "id", &["created_at", "updated_at"])
            .context(|| format!("restamping {table}"))?;
    }
    unreadable += restamp_table(conn, "document_collections", "id", &["updated_at"])
        .context(|| "restamping document_collections".to_string())?;
    if unreadable > 0 {
        crate::log(format_args!(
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

pub(super) fn apply_migration_94(conn: &Connection) -> Result<()> {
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
        crate::log(format_args!(
            "[store] migration 94: left {unreadable} job/notification timestamp(s) as they were; they are not RFC3339 and cannot be re-encoded"
        ));
    }
    Ok(())
}

pub(super) fn apply_migration_95(conn: &Connection) -> Result<()> {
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
        crate::log(format_args!(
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
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(match self {
            Held::Null => ValueRef::Null,
            Held::Integer(number) => ValueRef::Integer(*number),
            Held::Real(number) => ValueRef::Real(*number),
            Held::Text(bytes) => ValueRef::Text(bytes),
            Held::Blob(bytes) => ValueRef::Blob(bytes),
        }))
    }
}

fn parse_as_gos_time_parse(text: &str) -> Option<SystemTime> {
    let mut text = text.to_string();
    if matches!(text.as_bytes().get(11..13), Some([b'0'..=b'9', b':'])) {
        text.insert(11, '0');
    }
    golang::parse_rfc3339(&text)
}

fn restamped(stamp: &[u8]) -> Option<String> {
    let parsed = parse_as_gos_time_parse(str::from_utf8(stamp).ok()?)?;
    let mut encoded = golang::sortable(parsed);
    if encoded.starts_with('-') {
        encoded.insert(1, '0');
    }
    Some(encoded)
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
