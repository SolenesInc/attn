CREATE TABLE bots (
    id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    instructions TEXT NOT NULL DEFAULT '',
    instructions_version INTEGER NOT NULL DEFAULT 0,
    folder TEXT NOT NULL,
    session_id TEXT NOT NULL,
    last_line TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_bots_name ON bots(profile_id, name COLLATE NOCASE);
CREATE UNIQUE INDEX idx_bots_session ON bots(session_id);
