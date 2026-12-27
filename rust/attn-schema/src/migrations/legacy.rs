//! The migrations numbered up to 171 of Go's internal/store/sqlite.go.

mod automation_ids_migration;
mod delegation_preferences;
mod desktop_focus;
mod garden_profiles;
mod garden_watch_migration;
mod launch_desktops;
mod legacy_desktop_writer;
mod legacy_migration_policy;
mod profile_conversion;
mod profile_migration;
mod profiles;
mod sqlite;

pub(crate) use profiles::new_profile_entity_id;

use super::{Body, Migration};

pub(super) const LEGACY: &[Migration] = &[    Migration {
        version: 1,
        desc: "add head_sha to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN head_sha TEXT"),
    },
    Migration {
        version: 2,
        desc: "add head_branch to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN head_branch TEXT"),
    },
    Migration {
        version: 3,
        desc: "add comment_count to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN comment_count INTEGER NOT NULL DEFAULT 0"),
    },
    Migration {
        version: 4,
        desc: "add approved_by_me to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN approved_by_me INTEGER NOT NULL DEFAULT 0"),
    },
    Migration {
        version: 5,
        desc: "add heat_state to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN heat_state TEXT NOT NULL DEFAULT 'cold'"),
    },
    Migration {
        version: 6,
        desc: "add last_heat_activity_at to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN last_heat_activity_at TEXT"),
    },
    Migration {
        version: 7,
        desc: "add last_seen_ci_status to pr_interactions",
        body: Body::Sql("ALTER TABLE pr_interactions ADD COLUMN last_seen_ci_status TEXT"),
    },
    Migration {
        version: 8,
        desc: "add branch to sessions",
        body: Body::Sql("ALTER TABLE sessions ADD COLUMN branch TEXT"),
    },
    Migration {
        version: 9,
        desc: "add is_worktree to sessions",
        body: Body::Sql("ALTER TABLE sessions ADD COLUMN is_worktree INTEGER NOT NULL DEFAULT 0"),
    },
    Migration {
        version: 10,
        desc: "add main_repo to sessions",
        body: Body::Sql("ALTER TABLE sessions ADD COLUMN main_repo TEXT"),
    },
    Migration {
        version: 11,
        desc: "create recent_locations table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS recent_locations (
		path TEXT PRIMARY KEY,
		label TEXT NOT NULL,
		last_seen TEXT NOT NULL,
		use_count INTEGER NOT NULL DEFAULT 1
	)"),
    },
    Migration {
        version: 12,
        desc: "create reviews table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS reviews (
		id TEXT PRIMARY KEY,
		branch TEXT NOT NULL,
		pr_number INTEGER,
		repo_path TEXT NOT NULL,
		created_at TEXT NOT NULL,
		updated_at TEXT NOT NULL,
		UNIQUE(repo_path, branch)
	)"),
    },
    Migration {
        version: 13,
        desc: "create review_viewed_files table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS review_viewed_files (
		review_id TEXT NOT NULL,
		filepath TEXT NOT NULL,
		viewed_at TEXT NOT NULL,
		PRIMARY KEY (review_id, filepath),
		FOREIGN KEY (review_id) REFERENCES reviews(id) ON DELETE CASCADE
	)"),
    },
    Migration {
        version: 14,
        desc: "create review_comments table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS review_comments (
		id TEXT PRIMARY KEY,
		review_id TEXT NOT NULL,
		filepath TEXT NOT NULL,
		line_start INTEGER NOT NULL,
		line_end INTEGER NOT NULL,
		content TEXT NOT NULL,
		author TEXT NOT NULL,
		resolved INTEGER NOT NULL DEFAULT 0,
		created_at TEXT NOT NULL,
		FOREIGN KEY (review_id) REFERENCES reviews(id) ON DELETE CASCADE
	)"),
    },
    Migration {
        version: 15,
        desc: "add resolution tracking to review_comments",
        body: Body::Sql("
		ALTER TABLE review_comments ADD COLUMN resolved_by TEXT NOT NULL DEFAULT '';
		ALTER TABLE review_comments ADD COLUMN resolved_at TEXT NOT NULL DEFAULT '';
	"),
    },
    Migration {
        version: 16,
        desc: "create reviewer_sessions table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS reviewer_sessions (
		id TEXT PRIMARY KEY,
		review_id TEXT NOT NULL,
		commit_sha TEXT NOT NULL,
		transcript TEXT NOT NULL,
		started_at TEXT NOT NULL,
		completed_at TEXT,
		FOREIGN KEY (review_id) REFERENCES reviews(id) ON DELETE CASCADE
	)"),
    },
    Migration {
        version: 17,
        desc: "add wont_fix tracking to review_comments",
        body: Body::Sql("
		ALTER TABLE review_comments ADD COLUMN wont_fix INTEGER NOT NULL DEFAULT 0;
		ALTER TABLE review_comments ADD COLUMN wont_fix_by TEXT NOT NULL DEFAULT '';
		ALTER TABLE review_comments ADD COLUMN wont_fix_at TEXT NOT NULL DEFAULT '';
	"),
    },
    Migration {
        version: 18,
        desc: "create authors table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS authors (
		author TEXT PRIMARY KEY,
		muted INTEGER NOT NULL DEFAULT 0
	)"),
    },
    Migration {
        version: 19,
        desc: "add author to prs",
        body: Body::Sql("ALTER TABLE prs ADD COLUMN author TEXT NOT NULL DEFAULT ''"),
    },
    Migration {
        version: 20,
        desc: "add host to prs and migrate ids",
        body: Body::Code(sqlite::apply_migration_20),
    },
    Migration {
        version: 21,
        desc: "add agent to sessions",
        body: Body::Code(sqlite::apply_migration_21),
    },
    Migration {
        version: 22,
        desc: "add recoverable to sessions",
        body: Body::Code(sqlite::apply_migration_22),
    },
    Migration {
        version: 23,
        desc: "add resume_session_id to sessions",
        body: Body::Code(sqlite::apply_migration_23),
    },
    Migration {
        version: 24,
        desc: "create session_review_loops table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS session_review_loops (
		session_id TEXT PRIMARY KEY,
		status TEXT NOT NULL,
		preset_id TEXT,
		custom_prompt TEXT,
		resolved_prompt TEXT NOT NULL,
		iteration_count INTEGER NOT NULL DEFAULT 0,
		iteration_limit INTEGER NOT NULL,
		stop_requested INTEGER NOT NULL DEFAULT 0,
		advance_token TEXT NOT NULL,
		stop_reason TEXT,
		last_prompt_at TEXT,
		last_advance_at TEXT,
		last_user_input_at TEXT,
		created_at TEXT NOT NULL,
		updated_at TEXT NOT NULL,
		FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE CASCADE
	)"),
    },
    Migration {
        version: 25,
        desc: "create review_loop_runs table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS review_loop_runs (
		id TEXT PRIMARY KEY,
		source_session_id TEXT NOT NULL,
		repo_path TEXT NOT NULL,
		status TEXT NOT NULL,
		preset_id TEXT,
		custom_prompt TEXT,
		resolved_prompt TEXT NOT NULL,
		handoff_payload_json TEXT,
		iteration_count INTEGER NOT NULL DEFAULT 0,
		iteration_limit INTEGER NOT NULL,
		pending_interaction_id TEXT,
		last_decision TEXT,
		last_result_summary TEXT,
		last_error TEXT,
		stop_reason TEXT,
		created_at TEXT NOT NULL,
		updated_at TEXT NOT NULL,
		completed_at TEXT,
		FOREIGN KEY (source_session_id) REFERENCES sessions(id) ON DELETE CASCADE
	);
	CREATE INDEX IF NOT EXISTS idx_review_loop_runs_source_session_created_at
		ON review_loop_runs(source_session_id, created_at DESC);
	CREATE INDEX IF NOT EXISTS idx_review_loop_runs_status
		ON review_loop_runs(status);"),
    },
    Migration {
        version: 26,
        desc: "create review_loop_iterations table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS review_loop_iterations (
		id TEXT PRIMARY KEY,
		loop_id TEXT NOT NULL,
		iteration_number INTEGER NOT NULL,
		status TEXT NOT NULL,
		decision TEXT,
		summary TEXT,
		result_text TEXT,
		changes_made INTEGER,
		files_touched_json TEXT,
		blocking_reason TEXT,
		suggested_next_focus TEXT,
		structured_output_json TEXT,
		assistant_trace_json TEXT,
		error TEXT,
		started_at TEXT NOT NULL,
		completed_at TEXT,
		UNIQUE(loop_id, iteration_number),
		FOREIGN KEY (loop_id) REFERENCES review_loop_runs(id) ON DELETE CASCADE
	);
	CREATE INDEX IF NOT EXISTS idx_review_loop_iterations_loop_id_iteration_number
		ON review_loop_iterations(loop_id, iteration_number ASC);"),
    },
    Migration {
        version: 27,
        desc: "create review_loop_interactions table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS review_loop_interactions (
		id TEXT PRIMARY KEY,
		loop_id TEXT NOT NULL,
		iteration_id TEXT,
		kind TEXT NOT NULL,
		question TEXT NOT NULL,
		answer TEXT,
		status TEXT NOT NULL,
		created_at TEXT NOT NULL,
		answered_at TEXT,
		consumed_at TEXT,
		FOREIGN KEY (loop_id) REFERENCES review_loop_runs(id) ON DELETE CASCADE,
		FOREIGN KEY (iteration_id) REFERENCES review_loop_iterations(id) ON DELETE SET NULL
	);
	CREATE INDEX IF NOT EXISTS idx_review_loop_interactions_loop_id_created_at
		ON review_loop_interactions(loop_id, created_at ASC);
	CREATE INDEX IF NOT EXISTS idx_review_loop_interactions_status
		ON review_loop_interactions(status);"),
    },
    Migration {
        version: 28,
        desc: "add result_text to review_loop_iterations",
        body: Body::Code(sqlite::apply_migration_28),
    },
    Migration {
        version: 29,
        desc: "add change_stats_json to review_loop_iterations",
        body: Body::Code(sqlite::apply_migration_29),
    },
    Migration {
        version: 30,
        desc: "create workspace persistence tables",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS session_workspaces (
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
	CREATE INDEX IF NOT EXISTS idx_workspace_panes_runtime_id
		ON workspace_panes(runtime_id);"),
    },
    Migration {
        version: 31,
        desc: "add endpoint_id to sessions",
        body: Body::Code(sqlite::apply_migration_31),
    },
    Migration {
        version: 32,
        desc: "create endpoints table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS endpoints (
		id TEXT PRIMARY KEY,
		name TEXT NOT NULL,
		ssh_target TEXT NOT NULL,
		enabled INTEGER NOT NULL DEFAULT 1,
		created_at TEXT NOT NULL,
		updated_at TEXT NOT NULL
	)"),
    },
    Migration {
        version: 33,
        desc: "drop unused wont_fix columns from review_comments",
        body: Body::Code(sqlite::apply_migration_33),
    },
    Migration {
        version: 34,
        desc: "add profile to endpoints",
        body: Body::Code(sqlite::apply_migration_34),
    },
    Migration {
        version: 35,
        desc: "create canvas-workspaces table and add workspace_id to sessions",
        body: Body::Code(sqlite::apply_migration_35),
    },
    Migration {
        version: 36,
        desc: "create canvas workspace panels table",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS canvas_workspace_panels (
			workspace_id TEXT NOT NULL,
			panel_id TEXT NOT NULL,
			session_id TEXT NOT NULL,
			kind TEXT NOT NULL,
			title TEXT NOT NULL,
			world_x REAL NOT NULL,
			world_y REAL NOT NULL,
			width REAL NOT NULL,
			height REAL NOT NULL,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			PRIMARY KEY (workspace_id, panel_id)
		);
		CREATE UNIQUE INDEX IF NOT EXISTS idx_canvas_workspace_panels_session_id
			ON canvas_workspace_panels(session_id);
		CREATE INDEX IF NOT EXISTS idx_canvas_workspace_panels_workspace_id
			ON canvas_workspace_panels(workspace_id);
	"),
    },
    Migration {
        version: 37,
        desc: "migrate session layouts to workspace layouts",
        body: Body::Code(sqlite::apply_migration_37),
    },
    Migration {
        version: 38,
        desc: "add opaque agent metadata to sessions",
        body: Body::Code(sqlite::apply_migration_38),
    },
    Migration {
        version: 39,
        desc: "add agent driver report cursor to sessions",
        body: Body::Code(sqlite::apply_migration_39),
    },
    Migration {
        version: 40,
        desc: "add workspace pane lifecycle status",
        body: Body::Code(sqlite::apply_migration_40),
    },
    Migration {
        version: 41,
        desc: "move session mute state to workspaces",
        body: Body::Code(sqlite::apply_migration_41),
    },
    Migration {
        version: 42,
        desc: "create workspace contexts table",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS workspace_contexts (
			workspace_id TEXT PRIMARY KEY,
			content TEXT NOT NULL,
			revision INTEGER NOT NULL,
			updated_by_session_id TEXT NOT NULL,
			updated_at TEXT NOT NULL
		);
	"),
    },
    Migration {
        version: 43,
        desc: "create profile roles table",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS profile_roles (
			role TEXT PRIMARY KEY,
			session_id TEXT NOT NULL
		);
	"),
    },
    Migration {
        version: 44,
        desc: "create chief of staff dispatches table",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS chief_of_staff_dispatches (
			id TEXT PRIMARY KEY,
			chief_session_id TEXT NOT NULL,
			session_id TEXT NOT NULL UNIQUE,
			workspace_id TEXT NOT NULL,
			brief TEXT NOT NULL,
			label TEXT NOT NULL,
			agent TEXT NOT NULL,
			directory TEXT NOT NULL,
			branch TEXT NOT NULL DEFAULT '',
			latest_report TEXT NOT NULL DEFAULT '',
			reported_at TEXT NOT NULL DEFAULT '',
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_chief_dispatches_chief_created
			ON chief_of_staff_dispatches(chief_session_id, created_at DESC);
	"),
    },
    Migration {
        version: 45,
        desc: "add structured coordination report to chief dispatches",
        body: Body::Code(sqlite::apply_migration_45),
    },
    Migration {
        version: 46,
        desc: "create chief of staff dispatch messages table",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS chief_of_staff_dispatch_messages (
			id TEXT PRIMARY KEY,
			dispatch_id TEXT NOT NULL,
			sender_session_id TEXT NOT NULL,
			target_session_id TEXT NOT NULL,
			content TEXT NOT NULL,
			created_at TEXT NOT NULL,
			read_at TEXT NOT NULL DEFAULT '',
			acknowledged_at TEXT NOT NULL DEFAULT '',
			acknowledgement TEXT NOT NULL DEFAULT '',
			FOREIGN KEY(dispatch_id) REFERENCES chief_of_staff_dispatches(id) ON DELETE CASCADE
		);
		CREATE INDEX IF NOT EXISTS idx_chief_dispatch_messages_dispatch_created
			ON chief_of_staff_dispatch_messages(dispatch_id, created_at, id);
		CREATE INDEX IF NOT EXISTS idx_chief_dispatch_messages_target_unread
			ON chief_of_staff_dispatch_messages(target_session_id, read_at, created_at);
	"),
    },
    Migration {
        version: 47,
        desc: "create workspace context janitor backups table",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS workspace_context_janitor_backups (
			workspace_id TEXT PRIMARY KEY,
			source_revision INTEGER NOT NULL,
			source_content TEXT NOT NULL,
			result_revision INTEGER NOT NULL,
			agent TEXT NOT NULL,
			model TEXT NOT NULL,
			created_at TEXT NOT NULL
		);
	"),
    },
    Migration {
        version: 48,
        desc: "drop label from recent_locations",
        body: Body::Code(sqlite::apply_migration_48),
    },
    Migration {
        version: 49,
        desc: "add rank to workspaces",
        body: Body::Code(sqlite::apply_migration_49),
    },
    Migration {
        version: 50,
        desc: "repair missing workspace rank",
        body: Body::Code(sqlite::apply_migration_49),
    },
    Migration {
        version: 51,
        desc: "create workflow engine journal tables",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS workflow_runs (
    run_id TEXT PRIMARY KEY,
    script_path TEXT NOT NULL,
    script_hash TEXT NOT NULL,
    args_json TEXT,
    session_id TEXT,
    workspace_id TEXT,
    status TEXT NOT NULL,
    phase TEXT,
    harness TEXT,
    result_json TEXT,
    last_error TEXT,
    resumable INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_workflow_runs_status
    ON workflow_runs(status);
CREATE INDEX IF NOT EXISTS idx_workflow_runs_created_at
    ON workflow_runs(created_at DESC);
CREATE TABLE IF NOT EXISTS workflow_agent_calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL,
    ordinal TEXT NOT NULL,
    label TEXT,
    phase TEXT,
    prompt_hash TEXT,
    schema_hash TEXT,
    resolved_model TEXT,
    resolved_harness TEXT,
    agent_type TEXT,
    result_json TEXT,
    status TEXT NOT NULL,
    error TEXT,
    result_path TEXT,
    started_at TEXT,
    completed_at TEXT,
    UNIQUE(run_id, ordinal),
    FOREIGN KEY (run_id) REFERENCES workflow_runs(run_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_workflow_agent_calls_run_id
    ON workflow_agent_calls(run_id, id ASC);"),
    },
    Migration {
        version: 52,
        desc: "rename workspace context janitor backups to keeper compact backups",
        body: Body::Code(sqlite::apply_migration_52),
    },
    Migration {
        version: 53,
        desc: "add closed_state to chief of staff dispatches",
        body: Body::Code(sqlite::apply_migration_53),
    },
    Migration {
        version: 54,
        desc: "add pinned to workspaces",
        body: Body::Code(sqlite::apply_migration_54),
    },
    Migration {
        version: 55,
        desc: "create ticket tables",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS tickets (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL,
    description   TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL,
    assignee      TEXT NOT NULL DEFAULT '',
    cwd           TEXT NOT NULL DEFAULT '',
    last_agent_id TEXT NOT NULL DEFAULT '',
    project_id    TEXT NOT NULL DEFAULT '',
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    closed_at     TEXT NOT NULL DEFAULT '',
    archived_at   TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_tickets_status ON tickets(status);
CREATE INDEX IF NOT EXISTS idx_tickets_archived_closed
    ON tickets(archived_at, closed_at);
CREATE TABLE IF NOT EXISTS ticket_activity (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ticket_id   TEXT NOT NULL,
    kind        TEXT NOT NULL,
    author      TEXT NOT NULL DEFAULT '',
    from_status TEXT NOT NULL DEFAULT '',
    to_status   TEXT NOT NULL DEFAULT '',
    comment     TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    FOREIGN KEY (ticket_id) REFERENCES tickets(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_ticket_activity_ticket
    ON ticket_activity(ticket_id, id ASC);
CREATE TABLE IF NOT EXISTS ticket_attachments (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ticket_id   TEXT NOT NULL,
    filename    TEXT NOT NULL,
    path        TEXT NOT NULL DEFAULT '',
    note        TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    FOREIGN KEY (ticket_id) REFERENCES tickets(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_ticket_attachments_ticket
    ON ticket_attachments(ticket_id, id ASC);"),
    },
    Migration {
        version: 56,
        desc: "create ticket event log",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS ticket_events (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    ticket_id   TEXT NOT NULL,
    kind        TEXT NOT NULL,
    author      TEXT NOT NULL DEFAULT '',
    from_status TEXT NOT NULL DEFAULT '',
    to_status   TEXT NOT NULL DEFAULT '',
    comment     TEXT NOT NULL DEFAULT '',
    detail      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    FOREIGN KEY (ticket_id) REFERENCES tickets(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_ticket_events_ticket
    ON ticket_events(ticket_id, seq);
CREATE TABLE IF NOT EXISTS ticket_event_cursors (
    identity   TEXT NOT NULL,
    ticket_id  TEXT NOT NULL,
    cursor     INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (identity, ticket_id),
    FOREIGN KEY (ticket_id) REFERENCES tickets(id) ON DELETE CASCADE
);"),
    },
    Migration {
        version: 57,
        desc: "add resume_session_id to tickets",
        body: Body::Code(sqlite::apply_migration_57),
    },
    Migration {
        version: 58,
        desc: "create ticket subscriptions",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS ticket_subscriptions (
    identity   TEXT NOT NULL,
    ticket_id  TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (identity, ticket_id),
    FOREIGN KEY (ticket_id) REFERENCES tickets(id) ON DELETE CASCADE
);"),
    },
    Migration {
        version: 59,
        desc: "drop review_loop tables and settings",
        body: Body::Sql("
		DROP TABLE IF EXISTS review_loop_interactions;
		DROP TABLE IF EXISTS review_loop_iterations;
		DROP TABLE IF EXISTS review_loop_runs;
		DROP TABLE IF EXISTS session_review_loops;
		DELETE FROM settings WHERE key IN ('review_loop_prompt_presets','review_loop_last_preset','review_loop_last_prompt','review_loop_last_iterations','review_loop_model');
	"),
    },
    Migration {
        version: 60,
        desc: "add reconciled_at to tickets",
        body: Body::Code(sqlite::apply_migration_60),
    },
    Migration {
        version: 61,
        desc: "create tasks table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS tasks (
		id TEXT PRIMARY KEY,
		kind TEXT NOT NULL,
		subject TEXT NOT NULL,
		state TEXT NOT NULL,
		attempts INTEGER NOT NULL DEFAULT 0,
		next_attempt_at TEXT NOT NULL,
		last_error TEXT NOT NULL DEFAULT '',
		meta_json TEXT NOT NULL DEFAULT '',
		requeued INTEGER NOT NULL DEFAULT 0,
		created_at TEXT NOT NULL,
		updated_at TEXT NOT NULL
	)"),
    },
    Migration {
        version: 62,
        desc: "create notifications table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS notifications (
		id TEXT PRIMARY KEY,
		kind TEXT NOT NULL,
		title TEXT NOT NULL DEFAULT '',
		body TEXT NOT NULL DEFAULT '',
		detail TEXT NOT NULL DEFAULT '',
		source_kind TEXT NOT NULL DEFAULT '',
		source_id TEXT NOT NULL DEFAULT '',
		created_at TEXT NOT NULL,
		read_at TEXT NOT NULL DEFAULT ''
	);
	CREATE INDEX IF NOT EXISTS idx_notifications_created ON notifications(created_at)"),
    },
    Migration {
        version: 63,
        desc: "create presentation tables",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS presentations (
			id TEXT PRIMARY KEY,
			session_id TEXT NOT NULL,
			ticket_id TEXT,
			title TEXT NOT NULL,
			kind TEXT NOT NULL,
			repo_path TEXT NOT NULL,
			status TEXT NOT NULL DEFAULT 'open',
			created_at TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_presentations_session ON presentations(session_id);
		CREATE TABLE IF NOT EXISTS presentation_rounds (
			id TEXT PRIMARY KEY,
			presentation_id TEXT NOT NULL REFERENCES presentations(id) ON DELETE CASCADE,
			seq INTEGER NOT NULL,
			manifest_yaml TEXT NOT NULL,
			base_sha TEXT NOT NULL,
			head_sha TEXT NOT NULL,
			created_at TEXT NOT NULL,
			submitted_at TEXT,
			UNIQUE(presentation_id, seq)
		);
		CREATE TABLE IF NOT EXISTS presentation_comments (
			id TEXT PRIMARY KEY,
			round_id TEXT NOT NULL REFERENCES presentation_rounds(id) ON DELETE CASCADE,
			filepath TEXT NOT NULL,
			line_start INTEGER NOT NULL,
			line_end INTEGER NOT NULL,
			side TEXT NOT NULL,
			content TEXT NOT NULL,
			author TEXT NOT NULL DEFAULT 'user',
			created_at TEXT NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_presentation_comments_round ON presentation_comments(round_id);
	"),
    },
    Migration {
        version: 64,
        desc: "add closed_intentionally_at to sessions",
        body: Body::Code(sqlite::apply_migration_64),
    },
    Migration {
        version: 65,
        desc: "add verdict to presentation_rounds",
        body: Body::Code(sqlite::apply_migration_65),
    },
    Migration {
        version: 66,
        desc: "add durable ticket role ownership",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS ticket_role_owners (
			role TEXT NOT NULL,
			ticket_id TEXT NOT NULL,
			created_at TEXT NOT NULL DEFAULT '',
			PRIMARY KEY (role, ticket_id),
			FOREIGN KEY (ticket_id) REFERENCES tickets(id) ON DELETE CASCADE
		);
		CREATE INDEX IF NOT EXISTS idx_ticket_role_owners_ticket
			ON ticket_role_owners(ticket_id, role);
		INSERT OR IGNORE INTO ticket_role_owners (role, ticket_id, created_at)
		SELECT 'chief_of_staff', t.id, t.created_at
		FROM tickets t
		JOIN ticket_events e ON e.ticket_id = t.id AND e.kind = 'created'
		WHERE t.assignee != ''
			AND t.archived_at = ''
			AND t.status NOT IN ('done', 'failed', 'crashed')
			AND NOT EXISTS (
				SELECT 1 FROM ticket_events assigned
				WHERE assigned.ticket_id = t.id AND assigned.kind = 'assigned'
			);
	"),
    },
    Migration {
        version: 67,
        desc: "rename ticket artifact handover records to attachments",
        body: Body::Sql("
		UPDATE ticket_activity SET kind = 'attach' WHERE kind = 'handover';
		UPDATE ticket_events SET kind = 'attach_submitted' WHERE kind = 'handover_submitted';
	"),
    },
    Migration {
        version: 68,
        desc: "create markdown annotation drafts table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS markdown_annotation_drafts (
		path TEXT PRIMARY KEY,
		annotations_json TEXT NOT NULL,
		generation INTEGER NOT NULL,
		tombstone_generation INTEGER NOT NULL DEFAULT 0,
		updated_at TEXT NOT NULL
	)"),
    },
    Migration {
        version: 69,
        desc: "create ticket delivery attention table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS ticket_delivery_attention (
		observer_key TEXT PRIMARY KEY,
		last_attention_at TEXT NOT NULL
	)"),
    },
    Migration {
        version: 70,
        desc: "create delegation operations table",
        body: Body::Sql(sqlite::DELEGATION_OPERATIONS_SCHEMA),
    },
    Migration {
        version: 71,
        desc: "add delegation worktree ownership token",
        body: Body::Code(sqlite::apply_migration_71),
    },
    Migration {
        version: 72,
        desc: "add delegation initiating chief identity",
        body: Body::Code(sqlite::apply_migration_72),
    },
    Migration {
        version: 73,
        desc: "create automation foundation tables",
        body: Body::Code(sqlite::apply_migration_73),
    },
    Migration {
        version: 74,
        desc: "add GitHub automation observation and continuity",
        body: Body::Sql("
		CREATE TABLE IF NOT EXISTS automation_provider_cursors (
			definition_id TEXT NOT NULL,
			provider TEXT NOT NULL,
			scope TEXT NOT NULL,
			observed_at TEXT NOT NULL,
			PRIMARY KEY(definition_id, provider, scope),
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id)
		);
		CREATE TABLE IF NOT EXISTS automation_review_request_edges (
			definition_id TEXT NOT NULL,
			subject_key TEXT NOT NULL,
			host TEXT NOT NULL,
			active INTEGER NOT NULL DEFAULT 0,
			cycle INTEGER NOT NULL DEFAULT 0,
			accepted_cycle INTEGER NOT NULL DEFAULT 0,
			last_observed_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			PRIMARY KEY(definition_id, subject_key),
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id)
		);
		CREATE INDEX IF NOT EXISTS idx_automation_review_edges_host
			ON automation_review_request_edges(definition_id, host, active);
		CREATE TABLE IF NOT EXISTS automation_continuity_bindings (
			definition_id TEXT NOT NULL,
			continuity_key TEXT NOT NULL,
			ticket_id TEXT NOT NULL,
			session_id TEXT NOT NULL,
			workspace_id TEXT NOT NULL,
			pane_id TEXT NOT NULL,
			created_at TEXT NOT NULL,
			updated_at TEXT NOT NULL,
			PRIMARY KEY(definition_id, continuity_key),
			FOREIGN KEY(definition_id) REFERENCES automation_definitions(id)
		);
		CREATE TABLE IF NOT EXISTS automation_ticket_occurrence_events (
			run_id TEXT PRIMARY KEY,
			ticket_id TEXT NOT NULL,
			created_at TEXT NOT NULL,
			FOREIGN KEY(run_id) REFERENCES automation_runs(id),
			FOREIGN KEY(ticket_id) REFERENCES tickets(id)
		);
	"),
    },
    Migration {
        version: 75,
        desc: "persist the applied automation definition YAML",
        body: Body::Code(sqlite::apply_migration_75),
    },
    Migration {
        version: 76,
        desc: "automations v2: definitions clean slate",
        body: Body::Code(sqlite::apply_migration_76),
    },
    Migration {
        version: 77,
        desc: "automations v2: explicit run and binding state",
        body: Body::Code(sqlite::apply_migration_77),
    },
    Migration {
        version: 78,
        desc: "add launch_intent to sessions",
        body: Body::Code(sqlite::apply_migration_78),
    },
    Migration {
        version: 79,
        desc: "convert recoverable flag to session state",
        body: Body::Code(sqlite::apply_migration_79),
    },
    Migration {
        version: 80,
        desc: "create file_activity table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS file_activity (
		path TEXT NOT NULL,
		source TEXT NOT NULL,
		session_id TEXT,
		last_at TEXT NOT NULL,
		count INTEGER NOT NULL DEFAULT 1,
		PRIMARY KEY(path, source)
	);
	CREATE INDEX IF NOT EXISTS idx_file_activity_last_at ON file_activity(last_at DESC);"),
    },
    Migration {
        version: 81,
        desc: "add turn stamps to sessions",
        body: Body::Code(sqlite::apply_migration_81),
    },
    Migration {
        version: 82,
        desc: "define the ticket participant rule once as a view",
        body: Body::Sql("
		DROP VIEW IF EXISTS ticket_participants;
		CREATE VIEW ticket_participants (ticket_id, identity) AS
			SELECT id, assignee FROM tickets WHERE assignee != ''
			UNION
			SELECT e.ticket_id, e.author FROM ticket_events e
			WHERE e.author != '' AND e.kind != 'commented'
				AND NOT (
					e.kind = 'created' AND EXISTS (
						SELECT 1 FROM ticket_role_owners ro WHERE ro.ticket_id = e.ticket_id
					)
				)
			UNION
			SELECT ticket_id, identity FROM ticket_subscriptions WHERE identity != ''
			UNION
			SELECT ticket_id, ('role:' || role) FROM ticket_role_owners WHERE role != '';
	"),
    },
    Migration {
        version: 83,
        desc: "reserve tickets during delegation preparation",
        body: Body::Sql("
		CREATE UNIQUE INDEX IF NOT EXISTS idx_delegation_operations_active_ticket
			ON delegation_operations(ticket_id)
			WHERE ticket_id != '' AND state IN ('accepted', 'preparing');
	"),
    },
    Migration {
        version: 84,
        desc: "create event bus log and consumer cursors",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS bus_events (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL,
    subject    TEXT NOT NULL DEFAULT '',
    payload    TEXT NOT NULL DEFAULT '',
    source     TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_bus_events_name ON bus_events(name, seq);
CREATE INDEX IF NOT EXISTS idx_bus_events_subject ON bus_events(subject, seq);
CREATE TABLE IF NOT EXISTS bus_consumers (
    name       TEXT PRIMARY KEY,
    cursor     INTEGER NOT NULL DEFAULT 0,
    filter     TEXT NOT NULL DEFAULT '',
    enabled    INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL DEFAULT ''
);"),
    },
    Migration {
        version: 85,
        desc: "add the snooze deadline to sessions",
        body: Body::Code(sqlite::apply_migration_85),
    },
    Migration {
        version: 86,
        desc: "create session annotation drafts table",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS session_annotation_drafts (
		session_id TEXT PRIMARY KEY,
		annotations_json TEXT NOT NULL,
		generation INTEGER NOT NULL,
		tombstone_generation INTEGER NOT NULL DEFAULT 0,
		updated_at TEXT NOT NULL
	)"),
    },
    Migration {
        version: 87,
        desc: "create the durable job queue",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS jobs (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL,
    unique_key   TEXT NOT NULL DEFAULT '',
    priority     INTEGER NOT NULL DEFAULT 0,
    payload      TEXT NOT NULL DEFAULT '',
    result       TEXT NOT NULL DEFAULT '',
    state        TEXT NOT NULL,
    attempts     INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 0,
    scheduled_at TEXT NOT NULL,
    last_error   TEXT NOT NULL DEFAULT '',
    requeued     INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
-- Coalescing identity. Partial, because a job without a unique key is
-- deliberately distinct and any number of them may coexist.
CREATE UNIQUE INDEX IF NOT EXISTS idx_jobs_unique_key ON jobs(kind, unique_key) WHERE unique_key <> '';
-- The dispatch selection: claimable rows in the order they are claimed.
CREATE INDEX IF NOT EXISTS idx_jobs_eligible ON jobs(state, scheduled_at, priority DESC);"),
    },
    Migration {
        version: 88,
        desc: "create the document store",
        body: Body::Sql("CREATE TABLE IF NOT EXISTS documents (
    namespace  TEXT NOT NULL,
    collection TEXT NOT NULL,
    id         TEXT NOT NULL,
    body       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (namespace, collection, id)
);
-- Every query is scoped to one collection, so the primary key is also the
-- access path: a query scans the (namespace, collection) prefix and no further.
-- Declared fields carry no index of their own in v1 (see the A3 plan) — the
-- declaration is the contract, and the physical index waits for a measurement.
CREATE TABLE IF NOT EXISTS document_collections (
    namespace   TEXT NOT NULL,
    collection  TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (namespace, collection)
);"),
    },
    Migration {
        version: 89,
        desc: "rebuild the document store as a table per collection",
        body: Body::Code(sqlite::apply_migration_89),
    },
    Migration {
        version: 90,
        desc: "give every document a revision",
        body: Body::Code(sqlite::apply_migration_90),
    },
    Migration {
        version: 91,
        desc: "store document timestamps in an encoding that sorts",
        body: Body::Logged(sqlite::apply_migration_91),
    },
    Migration {
        version: 92,
        desc: "add the session pin and the satellite parent to sessions",
        body: Body::Code(sqlite::apply_migration_92),
    },
    Migration {
        version: 93,
        desc: "add the note to session annotation drafts",
        body: Body::Code(sqlite::apply_migration_93),
    },
    Migration {
        version: 94,
        desc: "store job and notification timestamps in an encoding that sorts",
        body: Body::Logged(sqlite::apply_migration_94),
    },
    Migration {
        version: 95,
        desc: "store turn, cursor and listing timestamps in an encoding that sorts",
        body: Body::Logged(sqlite::apply_migration_95),
    },
    Migration {
        version: 96,
        desc: "add the context-window cap pin to sessions",
        body: Body::Code(sqlite::apply_migration_96),
    },
    Migration {
        version: 97,
        desc: "add the activity line and its transcript cursor to sessions",
        body: Body::Code(sqlite::apply_migration_97),
    },
    Migration {
        version: 99,
        desc: "attribute role-acted ticket events to the role",
        body: Body::Code(sqlite::apply_migration_99),
    },
    Migration {
        version: 100,
        desc: "add the severity level to notifications",
        body: Body::Code(sqlite::apply_migration_100),
    },
    Migration {
        version: 101,
        desc: "create agent messages and drop the dispatch message table",
        body: Body::Sql(sqlite::MIGRATION_101_SQL),
    },
    Migration {
        version: 104,
        desc: "remember a parked supervised child across daemon restarts",
        body: Body::Sql(sqlite::MIGRATION_104_SQL),
    },
    Migration {
        version: 106,
        desc: "add durable per-session token cost state",
        body: Body::Code(sqlite::apply_migration_106),
    },
    Migration {
        version: 107,
        desc: "record which ticket event a delivery covered",
        body: Body::Code(sqlite::apply_migration_107),
    },
    Migration {
        version: 109,
        desc: "auto mode config, proposals and denials",
        body: Body::Sql(sqlite::MIGRATION_109_SQL),
    },
    Migration {
        version: 110,
        desc: "record which rule denied an auto mode call",
        body: Body::Code(sqlite::apply_migration_110),
    },
    Migration {
        version: 111,
        desc: "one pending auto mode proposal per asker",
        body: Body::Sql(sqlite::MIGRATION_111_SQL),
    },
    Migration {
        version: 114,
        desc: "auto mode judges from an ordered model list per layer",
        body: Body::Code(sqlite::apply_migration_114),
    },
    Migration {
        version: 117,
        desc: "index automation provenance lookups",
        body: Body::Sql(sqlite::MIGRATION_117_SQL),
    },
    Migration {
        version: 118,
        desc: "the ticket board's font scale becomes the garden's",
        body: Body::Sql(sqlite::MIGRATION_118_SQL),
    },
    Migration {
        version: 119,
        desc: "record review automation activation baselines",
        body: Body::Code(sqlite::apply_migration_119),
    },
    Migration {
        version: 120,
        desc: "watch seeds and coalesce their unread bells",
        body: Body::Sql(sqlite::MIGRATION_120_SQL),
    },
    Migration {
        version: 121,
        desc: "record the last observed model request per session",
        body: Body::Code(sqlite::apply_migration_121),
    },
    Migration {
        version: 122,
        desc: "journal the one-time legacy ticket recovery",
        body: Body::Sql(sqlite::MIGRATION_122_SQL),
    },
    Migration {
        version: 123,
        desc: "persist session transcript bindings",
        body: Body::Code(sqlite::apply_migration_123),
    },
    Migration {
        version: 124,
        desc: "one model list for both classifier passes",
        body: Body::Code(sqlite::apply_migration_124),
    },
    Migration {
        version: 125,
        desc: "the environment becomes slots the rules can look up",
        body: Body::Code(sqlite::apply_migration_125),
    },
    Migration {
        version: 126,
        desc: "seed slugs drop their stop words",
        body: Body::Code(sqlite::apply_migration_126),
    },
    Migration {
        version: 127,
        desc: "pull requests a session's agent opened",
        body: Body::Sql(sqlite::MIGRATION_127_SQL),
    },
    Migration {
        version: 128,
        desc: "session pull request refresh keeps its own pacing cursor",
        body: Body::Code(sqlite::apply_migration_128),
    },
    Migration {
        version: 129,
        desc: "the screen a session showed when its process exited",
        body: Body::Sql(sqlite::MIGRATION_129_SQL),
    },
    Migration {
        version: 130,
        desc: "intentional session teardown survives session removal",
        body: Body::Sql(sqlite::MIGRATION_130_SQL),
    },
    Migration {
        version: 131,
        desc: "repair partial agent driver cursor schemas",
        body: Body::Code(sqlite::apply_migration_131),
    },
    Migration {
        version: 132,
        desc: "separate agent mailbox receipts from message content",
        body: Body::Code(sqlite::apply_migration_132),
    },
    Migration {
        version: 133,
        desc: "index unread agent mailbox delivery",
        body: Body::Sql(sqlite::MIGRATION_133_SQL),
    },
    Migration {
        version: 134,
        desc: "remove the workspace context and the keeper duties",
        body: Body::Sql(sqlite::MIGRATION_134_SQL),
    },
    Migration {
        version: 135,
        desc: "closing a session records it instead of deleting it",
        body: Body::Code(sqlite::apply_migration_135),
    },
    Migration {
        version: 136,
        desc: "observed worktree state, the keep pin and the sweep log",
        body: Body::Code(sqlite::apply_migration_136),
    },
    Migration {
        version: 137,
        desc: "name the repository a session ran in so the ledger can filter by it",
        body: Body::Code(sqlite::apply_migration_137),
    },
    Migration {
        version: 138,
        desc: "persist delegation preferences",
        body: Body::Code(sqlite::apply_migration_138),
    },
    Migration {
        version: 139,
        desc: "convert dispatch notifications to Garden subscriptions",
        body: Body::Code(garden_watch_migration::migrate_garden_dispatch_watches),
    },
    Migration {
        version: 140,
        desc: "auto mode globs become prefix rules, hosts and an approval policy",
        body: Body::Code(sqlite::apply_migration_140),
    },
    Migration {
        version: 141,
        desc: "record where a plugin session's harness writes its transcript",
        body: Body::Code(sqlite::apply_migration_141),
    },
    Migration {
        version: 142,
        desc: "add explicit delegation recovery facts",
        body: Body::Code(sqlite::apply_migration_142),
    },
    Migration {
        version: 143,
        desc: "snapshot accepted delegation handovers",
        body: Body::Code(sqlite::apply_migration_143),
    },
    Migration {
        version: 144,
        desc: "snapshot accepted delegation parents",
        body: Body::Code(sqlite::apply_migration_144),
    },
    Migration {
        version: 145,
        desc: "move automation continuity from tickets to Garden seeds",
        body: Body::Code(sqlite::apply_migration_145),
    },
    Migration {
        version: 146,
        desc: "guardian model selection",
        body: Body::Code(sqlite::apply_migration_146),
    },
    Migration {
        version: 147,
        desc: "record structured task failure diagnostics",
        body: Body::Code(sqlite::apply_migration_147),
    },
    Migration {
        version: 148,
        desc: "durable Garden seed event handling",
        body: Body::Code(sqlite::apply_migration_148),
    },
    Migration {
        version: 149,
        desc: "index delegation session identity",
        body: Body::Sql(sqlite::MIGRATION_149_SQL),
    },
    Migration {
        version: 150,
        desc: "durable pull request readiness watches",
        body: Body::Code(sqlite::apply_migration_150),
    },
    Migration {
        version: 151,
        desc: "rename install profiles to instances",
        body: Body::Code(sqlite::apply_migration_151),
    },
    Migration {
        version: 152,
        desc: "file long-context session cost observations under their tier",
        body: Body::Logged(sqlite::apply_migration_152),
    },
    Migration {
        version: 153,
        desc: "keep every delegation preferences revision",
        body: Body::Code(delegation_preferences::apply_migration_153),
    },
    Migration {
        version: 154,
        desc: "record when a session's agent process launched",
        body: Body::Code(sqlite::apply_migration_154),
    },
    Migration {
        version: 155,
        desc: "session last-seen stamps move to UTC so the ledger window compares instants",
        body: Body::Code(sqlite::apply_migration_155),
    },
    Migration {
        version: 156,
        desc: "drop session todos",
        body: Body::Code(sqlite::apply_migration_156),
    },
    Migration {
        version: 157,
        desc: "retire the apps platform state",
        body: Body::Code(sqlite::apply_migration_157),
    },
    Migration {
        version: 158,
        desc: "create profiles, desktops and their panes beside the workspace tables",
        body: Body::Code(sqlite::apply_migration_158),
    },
    Migration {
        version: 159,
        desc: "convert legacy workspaces into the Default profile and its desktops",
        body: Body::Code(profile_conversion::apply_profile_conversion),
    },
    Migration {
        version: 160,
        desc: "record the profile each crew member belongs to",
        body: Body::Sql(sqlite::MIGRATION_160_SQL),
    },
    Migration {
        version: 161,
        desc: "give each profile its own chief of staff",
        body: Body::Code(sqlite::apply_migration_161),
    },
    Migration {
        version: 162,
        desc: "drop the retired workspace tables and columns",
        body: Body::Code(sqlite::apply_migration_162),
    },
    Migration {
        version: 163,
        desc: "file GPT-6.1 Sol long-context observations under their tier",
        body: Body::Logged(sqlite::apply_migration_163),
    },
    Migration {
        version: 164,
        desc: "keep conversations referenced by open work",
        body: Body::Sql(sqlite::MIGRATION_164_SQL),
    },
    Migration {
        version: 165,
        desc: "scope the Garden to profiles",
        body: Body::Code(garden_profiles::migrate_garden_profiles),
    },
    Migration {
        version: 166,
        desc: "pin and forget kept conversations",
        body: Body::Code(sqlite::apply_migration_166),
    },
    Migration {
        version: 167,
        desc: "place background launches and remember the desktop each item starts on",
        body: Body::Code(launch_desktops::apply_migration_167),
    },
    Migration {
        version: 168,
        desc: "addressed inbox delivery",
        body: Body::Sql(sqlite::MIGRATION_168_SQL),
    },
    Migration {
        version: 169,
        desc: "record the session a successor replaced in its terminal, and the terminal each pane holds",
        body: Body::Code(sqlite::apply_migration_169),
    },
    Migration {
        version: 170,
        desc: "let several terminal tiles show one session",
        body: Body::Sql(sqlite::MIGRATION_170_SQL),
    },
    Migration {
        version: 171,
        desc: "remember the focus order of each desktop",
        body: Body::Code(desktop_focus::add_desktop_focus_history),
    },
];
