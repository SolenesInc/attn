ALTER TABLE automation_runs ADD COLUMN exit_code INTEGER;
ALTER TABLE automation_definitions ADD COLUMN changed_by TEXT NOT NULL DEFAULT '';
