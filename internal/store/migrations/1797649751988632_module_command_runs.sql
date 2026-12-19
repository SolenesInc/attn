CREATE TABLE module_command_runs (
  profile_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  module TEXT NOT NULL,
  command TEXT NOT NULL,
  program TEXT NOT NULL,
  caller TEXT NOT NULL,
  outcome TEXT NOT NULL DEFAULT '',
  reason TEXT NOT NULL DEFAULT '',
  started_at TEXT NOT NULL,
  ended_at TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (profile_id, run_id)
);
