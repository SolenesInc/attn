CREATE TABLE live_docs (
    path TEXT PRIMARY KEY,
    written_rev INTEGER NOT NULL,
    written TEXT NOT NULL,
    reconcile TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE live_doc_ops (
    path TEXT NOT NULL,
    rev INTEGER NOT NULL,
    entry TEXT NOT NULL,
    PRIMARY KEY (path, rev)
);