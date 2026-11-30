ALTER TABLE inbox_items ADD COLUMN notice TEXT NOT NULL DEFAULT '';
CREATE TABLE notice_runs (
	id INTEGER PRIMARY KEY,
	profile_id TEXT NOT NULL,
	ended_at TEXT NOT NULL,
	session_id TEXT NOT NULL,
	tokens_in INTEGER,
	tokens_out INTEGER,
	usd REAL,
	report_id TEXT NOT NULL DEFAULT ''
);
CREATE UNIQUE INDEX notice_runs_report ON notice_runs(report_id) WHERE report_id != '';
