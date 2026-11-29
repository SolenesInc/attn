CREATE TABLE inbox_doorbells (session_id TEXT PRIMARY KEY, rung_at TEXT NOT NULL DEFAULT '', pending_input TEXT NOT NULL DEFAULT '');
INSERT INTO inbox_doorbells(session_id, rung_at)
  SELECT substr(address, 9), outstanding_at FROM inbox_delivery
  WHERE address GLOB 'session:*' AND outstanding_at <> '';
INSERT INTO inbox_doorbells(session_id, pending_input)
  SELECT json_extract(pending_input, '$.message.session_id'), pending_input FROM inbox_delivery
  WHERE pending_input <> '' AND json_extract(pending_input, '$.message.session_id') IS NOT NULL
  ORDER BY address
  ON CONFLICT(session_id) DO UPDATE SET pending_input = excluded.pending_input WHERE inbox_doorbells.pending_input = '';
DELETE FROM inbox_delivery WHERE address GLOB 'session:*' OR outstanding_at = '';
ALTER TABLE inbox_delivery DROP COLUMN pending_input;
