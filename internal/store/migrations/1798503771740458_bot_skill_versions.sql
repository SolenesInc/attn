CREATE TABLE bot_skill_versions (
	bot_id TEXT NOT NULL,
	skill TEXT NOT NULL,
	version INTEGER NOT NULL,
	title TEXT NOT NULL,
	description TEXT NOT NULL,
	files TEXT NOT NULL,
	restored_from INTEGER,
	saved_at TEXT NOT NULL,
	PRIMARY KEY (bot_id, skill, version)
);
CREATE TABLE bot_skill_files (
	bot_id TEXT NOT NULL,
	hash TEXT NOT NULL,
	content BLOB NOT NULL,
	PRIMARY KEY (bot_id, hash)
);
