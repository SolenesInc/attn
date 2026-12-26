ALTER TABLE entry ADD COLUMN aside INTEGER NOT NULL DEFAULT 0;
ALTER TABLE input ADD COLUMN go_back TEXT NOT NULL DEFAULT '';
ALTER TABLE chat ADD COLUMN open_from TEXT NOT NULL DEFAULT '';
ALTER TABLE chat ADD COLUMN turned_at INTEGER NOT NULL DEFAULT 0;

CREATE INDEX entry_aside ON entry (chat, aside, seq) WHERE aside != 0;

CREATE TABLE session_mark (
	chat TEXT NOT NULL,
	entry INTEGER NOT NULL,
	harness TEXT NOT NULL,
	session TEXT NOT NULL,
	at TEXT NOT NULL,
	applied TEXT NOT NULL,
	PRIMARY KEY (chat, entry)
);

CREATE TABLE go_back (
	chat TEXT NOT NULL,
	entry INTEGER NOT NULL,
	point INTEGER NOT NULL,
	PRIMARY KEY (chat, entry)
);

CREATE TABLE aside_session (
	chat TEXT NOT NULL,
	go_back INTEGER NOT NULL,
	harness TEXT NOT NULL,
	session TEXT NOT NULL,
	config TEXT NOT NULL,
	seen INTEGER NOT NULL,
	applied TEXT NOT NULL,
	open_from TEXT NOT NULL,
	held_chat INTEGER NOT NULL,
	PRIMARY KEY (chat, go_back, harness)
);

CREATE INDEX aside_session_session ON aside_session (session);
