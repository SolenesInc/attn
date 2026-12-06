DELETE FROM settings WHERE key = 'disabled_plugins' AND copied_from != '';
DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = 'disabled_plugins';
