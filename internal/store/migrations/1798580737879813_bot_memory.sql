CREATE TABLE bot_memory (
	bot_id TEXT NOT NULL,
	fact INTEGER NOT NULL,
	version INTEGER NOT NULL,
	change INTEGER NOT NULL,
	text TEXT NOT NULL,
	quote TEXT NOT NULL,
	quoted_at TEXT NOT NULL,
	doubt TEXT NOT NULL,
	doubted_at TEXT NOT NULL,
	removed INTEGER NOT NULL,
	restored_from INTEGER,
	made_by TEXT NOT NULL,
	made_in TEXT NOT NULL,
	saved_at TEXT NOT NULL,
	PRIMARY KEY (bot_id, fact, version)
);
