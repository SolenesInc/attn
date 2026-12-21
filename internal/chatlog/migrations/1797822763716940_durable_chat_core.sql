ALTER TABLE chat ADD COLUMN stopped_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat ADD COLUMN journal_ended TEXT NOT NULL DEFAULT '';
ALTER TABLE input ADD COLUMN ring_settled INTEGER NOT NULL DEFAULT 0;

UPDATE input
SET ring_settled = 1
WHERE state != 'stored' OR ring = '';
