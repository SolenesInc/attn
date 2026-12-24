//! Go's internal/store/migration_1795348015053781_name_the_harness_new_sessions_ran_on.go.

pub(super) const SQL: &str = r"INSERT INTO settings (key, value) SELECT 'new_session_agent', 'claude'
		WHERE EXISTS (SELECT 1 FROM document_collections)
		AND NOT EXISTS (SELECT 1 FROM settings WHERE key = 'new_session_agent' AND (copied_from != '' OR TRIM(COALESCE(value, '')) != ''))
		ON CONFLICT (key, copied_from) DO UPDATE SET value = excluded.value";
