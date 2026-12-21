package store

import (
	"database/sql"
	"fmt"
	"slices"
)

const splitStorageMigrationVersion = 1797838018224678

var legacyMachineTables = []string{
	"worktrees",
	"monitored_worktree_repositories",
	"forgotten_worktree_pins",
	"repo_integration_branches",
	"repo_merged_branches",
	"worktree_sweep_log",
	"saved_checkouts",
	"adapter_terminals",
	"supervised_parks",
}

const sessionsWithRuntimeViewSQL = `CREATE VIEW sessions_with_runtime AS SELECT s.*, COALESCE(r.state, 'launching') AS state, COALESCE(r.state_since, s.created_at) AS state_since, COALESCE(r.state_updated_at, s.created_at) AS state_updated_at, COALESCE(r.last_seen, s.created_at) AS last_seen, r.branch AS branch, COALESCE(r.is_worktree, 0) AS is_worktree, r.main_repo AS main_repo, COALESCE(r.repository, '') AS repository, COALESCE(r.repository_origin, '') AS repository_origin, COALESCE(r.agent_metadata, '') AS agent_metadata, COALESCE(r.agent_driver_plugin_name, '') AS agent_driver_plugin_name, COALESCE(r.agent_driver_run_id, '') AS agent_driver_run_id, COALESCE(r.agent_driver_report_seq, 0) AS agent_driver_report_seq, COALESCE(r.agent_driver_route, '') AS agent_driver_route, COALESCE(r.agent_driver_transcript_path, '') AS agent_driver_transcript_path, COALESCE(r.turn_settled_at, '') AS turn_settled_at, COALESCE(r.turn_opened_at, '') AS turn_opened_at, COALESCE(r.turn_snoozed_until, '') AS turn_snoozed_until, COALESCE(r.turn_agent_at, '') AS turn_agent_at, COALESCE(r.turn_requested_at, '') AS turn_requested_at, r.last_model_request_at AS last_model_request_at, COALESCE(r.harness_title, '') AS harness_title, COALESCE(r.session_cost_json, '') AS session_cost_json, COALESCE(r.pending_conversations, '') AS pending_conversations, COALESCE(r.pull_requests, '') AS pull_requests FROM sessions s LEFT JOIN session_runtime r ON r.session_id = s.id`

func init() {
	registerMigration(migration{
		version: splitStorageMigrationVersion,
		desc:    "split home machine mirror storage",
		apply:   applyMigration1797838018224678,
	})
}

func applyMigration1797838018224678(tx *sql.Tx) error {
	drops := []string{
		`DROP TRIGGER IF EXISTS refuse_copied_sessions_delete`,
		`DROP TRIGGER IF EXISTS refuse_copied_sessions_insert`,
		`DROP TRIGGER IF EXISTS refuse_copied_sessions_update`,
		`DROP TRIGGER IF EXISTS refuse_copied_settings_delete`,
		`DROP TRIGGER IF EXISTS refuse_copied_settings_insert`,
		`DROP TRIGGER IF EXISTS refuse_copied_settings_update`,
		`DROP TRIGGER IF EXISTS refuse_copied_terminal_bindings_delete`,
		`DROP TRIGGER IF EXISTS refuse_copied_terminal_bindings_insert`,
		`DROP TRIGGER IF EXISTS refuse_copied_terminal_bindings_update`,
		`DROP TRIGGER IF EXISTS outpost_copy_setting_delete`,
		`DROP TRIGGER IF EXISTS outpost_copy_setting_insert`,
		`DROP TRIGGER IF EXISTS outpost_copy_setting_update`,
		`DROP TRIGGER IF EXISTS outpost_copy_approval_rule_delete`,
		`DROP TRIGGER IF EXISTS outpost_copy_approval_rule_insert`,
		`DROP VIEW IF EXISTS sessions_with_runtime`,
	}
	for _, stmt := range drops {
		if _, err := tx.Exec(stmt); err != nil {
			return fmt.Errorf("%s: %w", stmt, err)
		}
	}

	for _, table := range slices.Backward(legacyMachineTables) {
		if _, err := tx.Exec(`DROP TABLE IF EXISTS ` + table); err != nil {
			return fmt.Errorf("drop %s: %w", table, err)
		}
	}

	cleanups := []string{
		`DELETE FROM terminal_bindings WHERE session_id IN (SELECT id FROM sessions WHERE copied_from != '')`,
		`DELETE FROM session_runtime WHERE home_id != '' OR session_id IN (SELECT id FROM sessions WHERE copied_from != '')`,
		`DELETE FROM sessions WHERE copied_from != ''`,
		`DELETE FROM approval_rules WHERE copied_from != ''`,
		`CREATE TABLE settings_home (key TEXT PRIMARY KEY, value TEXT)`,
		`INSERT INTO settings_home (key, value) SELECT key, value FROM settings WHERE copied_from = '' AND (attn_home_setting(key) OR key = 'disabled_plugins')`,
		`DROP TABLE settings`,
		`ALTER TABLE settings_home RENAME TO settings`,
		`ALTER TABLE sessions DROP COLUMN copied_from`,
		`ALTER TABLE approval_rules DROP COLUMN copied_from`,
		`ALTER TABLE session_runtime DROP COLUMN home_id`,
		sessionsWithRuntimeViewSQL,
		`CREATE TRIGGER outpost_copy_approval_rule_delete AFTER DELETE ON approval_rules BEGIN DELETE FROM outpost_outbox WHERE tbl = 'approval_rules' AND key = OLD.id; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'approval_rules', OLD.id FROM machines WHERE transport != 'self'; END`,
		`CREATE TRIGGER outpost_copy_approval_rule_insert AFTER INSERT ON approval_rules BEGIN DELETE FROM outpost_outbox WHERE tbl = 'approval_rules' AND key = NEW.id; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'approval_rules', NEW.id FROM machines WHERE transport != 'self'; END`,
		`CREATE TRIGGER outpost_copy_setting_delete AFTER DELETE ON settings WHEN attn_home_setting(OLD.key) BEGIN DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = OLD.key; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'settings', OLD.key FROM machines WHERE transport != 'self'; END`,
		`CREATE TRIGGER outpost_copy_setting_insert AFTER INSERT ON settings WHEN attn_home_setting(NEW.key) BEGIN DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = NEW.key; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'settings', NEW.key FROM machines WHERE transport != 'self'; END`,
		`CREATE TRIGGER outpost_copy_setting_update AFTER UPDATE ON settings WHEN attn_home_setting(NEW.key) BEGIN DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = NEW.key; INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'settings', NEW.key FROM machines WHERE transport != 'self'; END`,
	}
	for _, stmt := range cleanups {
		if _, err := tx.Exec(stmt); err != nil {
			return fmt.Errorf("%s: %w", stmt, err)
		}
	}
	return nil
}
