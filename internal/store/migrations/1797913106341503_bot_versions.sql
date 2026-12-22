CREATE TABLE bot_versions (
    bot_id TEXT NOT NULL,
    what TEXT NOT NULL,
    version INTEGER NOT NULL,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    restored_from INTEGER,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, what, version)
);
ALTER TABLE bots ADD COLUMN description_version INTEGER NOT NULL DEFAULT 0;
UPDATE bots SET instructions_version = 0;
ALTER TABLE bots DROP COLUMN description;
ALTER TABLE bots DROP COLUMN instructions;
