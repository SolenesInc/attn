CREATE TABLE held (
	chat TEXT NOT NULL,
	call TEXT NOT NULL,
	request BLOB NOT NULL,
	choice TEXT NOT NULL DEFAULT '',
	words TEXT NOT NULL DEFAULT '',
	PRIMARY KEY (chat, call)
);
