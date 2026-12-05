DELETE FROM settings WHERE key = 'projects_directory' AND copied_from != '';
DELETE FROM outpost_outbox WHERE tbl = 'settings' AND key = 'projects_directory';
ALTER TABLE machines ADD COLUMN projects_directory TEXT NOT NULL DEFAULT '';
