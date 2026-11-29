ALTER TABLE model_calls ADD COLUMN task TEXT NOT NULL DEFAULT '';
ALTER TABLE model_calls ADD COLUMN session_id TEXT NOT NULL DEFAULT '';
ALTER TABLE model_calls ADD COLUMN usd_source TEXT NOT NULL DEFAULT '';
ALTER TABLE model_calls ADD COLUMN report_id TEXT NOT NULL DEFAULT '';
UPDATE model_calls SET task = 'paired-sender', usd_source = CASE WHEN cost_usd > 0 THEN 'reported' ELSE 'unpriced' END;
CREATE UNIQUE INDEX model_calls_report ON model_calls(report_id) WHERE report_id != '';
