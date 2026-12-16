CREATE TABLE saved_checkouts (
    generation TEXT PRIMARY KEY,
    main_repo TEXT NOT NULL,
    path TEXT NOT NULL,
    branch TEXT NOT NULL,
    phase TEXT NOT NULL,
    ref TEXT NOT NULL,
    git_commit TEXT NOT NULL DEFAULT '',
    head TEXT NOT NULL DEFAULT '',
    git_dir TEXT NOT NULL DEFAULT '',
    ignored TEXT NOT NULL DEFAULT '[]',
    failure TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX saved_checkouts_path ON saved_checkouts(path);
CREATE INDEX saved_checkouts_branch ON saved_checkouts(main_repo, branch);
