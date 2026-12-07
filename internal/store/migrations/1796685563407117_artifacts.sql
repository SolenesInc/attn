CREATE TABLE artifacts (
	id TEXT PRIMARY KEY,
	profile_id TEXT NOT NULL,
	owner_seed_id TEXT,
	owner_session_id TEXT,
	name TEXT NOT NULL,
	created_at_ms INTEGER NOT NULL,
	withdrawn_at_ms INTEGER,
	CHECK ((owner_seed_id IS NULL) != (owner_session_id IS NULL))
);

CREATE UNIQUE INDEX idx_artifacts_live_name ON artifacts(profile_id, ifnull(owner_seed_id, ''), ifnull(owner_session_id, ''), name) WHERE withdrawn_at_ms IS NULL;

CREATE TABLE artifact_versions (
	artifact_id TEXT NOT NULL REFERENCES artifacts(id),
	version INTEGER NOT NULL,
	sha256 TEXT NOT NULL,
	bytes INTEGER NOT NULL,
	states TEXT NOT NULL,
	width INTEGER NOT NULL,
	published_by TEXT NOT NULL,
	published_at_ms INTEGER NOT NULL,
	PRIMARY KEY (artifact_id, version)
);
