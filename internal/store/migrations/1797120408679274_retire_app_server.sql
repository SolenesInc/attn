DROP TABLE plugin_server_owners;
DROP TABLE legacy_server_terminal_backfill;
DELETE FROM adapter_terminals WHERE owner = 'appserver';
DELETE FROM settings WHERE key = 'sigma_enabled';
DROP TABLE session_subagent_feeds;
ALTER TABLE session_runtime DROP COLUMN server_entry;
ALTER TABLE session_runtime DROP COLUMN server_usage_baseline;
