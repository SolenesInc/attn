CREATE TABLE session_launches (
    session_id TEXT PRIMARY KEY,
    request TEXT NOT NULL,
    steps TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
