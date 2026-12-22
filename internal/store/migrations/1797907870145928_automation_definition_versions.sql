CREATE TABLE automation_definition_versions (
    definition_id INTEGER NOT NULL REFERENCES automation_definitions(id),
    revision INTEGER NOT NULL,
    spec_json TEXT NOT NULL,
    removed INTEGER NOT NULL DEFAULT 0,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (definition_id, revision)
);
