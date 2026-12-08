CREATE TABLE chat (
	id TEXT PRIMARY KEY,
	position INTEGER NOT NULL,
	agent_session TEXT NOT NULL DEFAULT '',
	journal_host TEXT NOT NULL DEFAULT '',
	journal_offset INTEGER NOT NULL DEFAULT 0,
	out_seq INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE entry (
	chat TEXT NOT NULL,
	seq INTEGER NOT NULL,
	id TEXT NOT NULL,
	kind TEXT NOT NULL,
	data TEXT NOT NULL,
	changed INTEGER NOT NULL,
	PRIMARY KEY (chat, seq),
	UNIQUE (chat, id)
);

CREATE INDEX entry_changed ON entry (chat, changed);

CREATE TABLE input (
	chat TEXT NOT NULL,
	id TEXT NOT NULL,
	seq INTEGER NOT NULL,
	author_id TEXT NOT NULL,
	author_name TEXT NOT NULL,
	text TEXT NOT NULL,
	turn TEXT NOT NULL,
	state TEXT NOT NULL,
	PRIMARY KEY (chat, id)
);

CREATE TABLE outbox (
	chat TEXT NOT NULL,
	seq INTEGER NOT NULL,
	line TEXT NOT NULL,
	PRIMARY KEY (chat, seq)
);

CREATE TABLE waiting (
	chat TEXT NOT NULL,
	rpc_id INTEGER NOT NULL,
	method TEXT NOT NULL,
	input TEXT NOT NULL,
	PRIMARY KEY (chat, rpc_id)
);
