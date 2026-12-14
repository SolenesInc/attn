ALTER TABLE chat ADD COLUMN harness TEXT NOT NULL DEFAULT '';
ALTER TABLE chat ADD COLUMN leaving_for TEXT NOT NULL DEFAULT '';
ALTER TABLE chat ADD COLUMN owed INTEGER;

CREATE TABLE harness_session (
	chat TEXT NOT NULL,
	harness TEXT NOT NULL,
	session TEXT NOT NULL,
	config TEXT NOT NULL,
	seen INTEGER NOT NULL,
	PRIMARY KEY (chat, harness)
);

CREATE INDEX harness_session_session ON harness_session (session);
