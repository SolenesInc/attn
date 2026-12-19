CREATE TABLE attndoc_conversion_lru (
    profile_id TEXT NOT NULL,
    canonical_path TEXT NOT NULL,
    exported_md_sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    updated_at TEXT NOT NULL,
    doc_json TEXT NOT NULL,
    exported_md TEXT NOT NULL,
    PRIMARY KEY (profile_id, canonical_path)
);

CREATE INDEX idx_attndoc_conversion_lru_hash
    ON attndoc_conversion_lru (profile_id, exported_md_sha256, updated_at);

CREATE INDEX idx_attndoc_conversion_lru_updated
    ON attndoc_conversion_lru (profile_id, updated_at, canonical_path, size_bytes);

CREATE TABLE attndoc_linked_copies (
    profile_id TEXT NOT NULL,
    notebook_path TEXT NOT NULL,
    source_machine_path TEXT NOT NULL,
    source_host TEXT NOT NULL DEFAULT '',
    base_sha256 TEXT NOT NULL,
    base_content TEXT NOT NULL,
    slices_json TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (profile_id, notebook_path)
);
