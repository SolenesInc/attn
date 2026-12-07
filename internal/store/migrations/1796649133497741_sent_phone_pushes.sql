CREATE TABLE sent_phone_pushes (
	id TEXT NOT NULL,
	profile_id TEXT NOT NULL,
	session_id TEXT NOT NULL,
	phone_id TEXT NOT NULL,
	sent_at_ms INTEGER NOT NULL,
	PRIMARY KEY (id, profile_id, phone_id)
);

CREATE INDEX idx_sent_phone_pushes_session ON sent_phone_pushes(profile_id, session_id);
