CREATE TABLE clients (
  id           TEXT PRIMARY KEY,
  profile_id   TEXT NOT NULL,
  name         TEXT NOT NULL COLLATE NOCASE,
  kind         TEXT NOT NULL CHECK (kind IN ('sender', 'mcp')),
  token_hash   TEXT UNIQUE,
  created_at   TEXT NOT NULL,
  last_used_at TEXT NOT NULL DEFAULT '',
  revoked_at   TEXT NOT NULL DEFAULT ''
);
CREATE UNIQUE INDEX clients_live_name ON clients(profile_id, name) WHERE revoked_at = '';
CREATE INDEX clients_profile_live ON clients(profile_id) WHERE revoked_at = '';

INSERT INTO clients (id, profile_id, name, kind, token_hash, created_at, last_used_at)
SELECT id, profile_id, name, 'sender', token_hash, created_at, last_used_at
FROM paired_senders;
DROP TABLE paired_senders;
