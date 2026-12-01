CREATE TABLE held_phone_pushes (
	fact TEXT NOT NULL,
	subject TEXT NOT NULL,
	kind TEXT NOT NULL,
	episode TEXT NOT NULL DEFAULT '',
	turn_opened_at TEXT NOT NULL DEFAULT '',
	run INTEGER NOT NULL DEFAULT 0,
	PRIMARY KEY (fact, subject)
);
