INSERT INTO settings (key, value)
SELECT 'surfaces_enabled', value FROM settings WHERE key = 'views_enabled'
ON CONFLICT (key) DO UPDATE SET value = excluded.value
WHERE lower(trim(excluded.value)) IN ('1', 'true', 'yes', 'on');
DELETE FROM settings WHERE key = 'views_enabled';
