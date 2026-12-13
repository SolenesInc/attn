DROP TABLE plugin_server_owners;
DROP TABLE legacy_server_terminal_backfill;
DELETE FROM adapter_terminals WHERE owner = 'appserver';
DELETE FROM settings WHERE key = 'sigma_enabled';
