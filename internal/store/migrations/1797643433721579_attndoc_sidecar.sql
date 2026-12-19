CREATE TABLE attndoc_sidecar (
    profile_id TEXT NOT NULL,
    doc_key TEXT NOT NULL,
    rev INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL,
    PRIMARY KEY (profile_id, doc_key)
);

CREATE TABLE attndoc_sidecar_ops (
    profile_id TEXT NOT NULL,
    doc_key TEXT NOT NULL,
    rev INTEGER NOT NULL,
    op_id TEXT NOT NULL,
    client_id TEXT NOT NULL,
    ops TEXT NOT NULL,
    author TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    PRIMARY KEY (profile_id, doc_key, rev)
);

CREATE INDEX idx_attndoc_sidecar_ops_op_id ON attndoc_sidecar_ops (profile_id, doc_key, op_id);
