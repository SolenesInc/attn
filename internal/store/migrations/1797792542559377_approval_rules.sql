CREATE TABLE approval_rules (
	id TEXT PRIMARY KEY,
	profile_id TEXT NOT NULL,
	tool TEXT NOT NULL,
	pattern TEXT NOT NULL,
	scope TEXT NOT NULL CHECK (scope IN ('session', 'always')),
	made_in TEXT NOT NULL,
	made_at TEXT NOT NULL
);
CREATE UNIQUE INDEX approval_rules_once ON approval_rules(profile_id, scope, CASE scope WHEN 'session' THEN made_in ELSE '' END, tool, pattern);
CREATE INDEX approval_rules_by_session ON approval_rules(made_in) WHERE scope = 'session';
