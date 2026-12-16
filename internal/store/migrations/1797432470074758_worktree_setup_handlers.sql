ALTER TABLE worktrees ADD COLUMN setup_plugins TEXT;
ALTER TABLE saved_checkouts ADD COLUMN setup_plugins TEXT;
ALTER TABLE saved_checkouts ADD COLUMN setup TEXT NOT NULL DEFAULT '[]';
