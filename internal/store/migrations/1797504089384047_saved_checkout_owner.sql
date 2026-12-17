ALTER TABLE saved_checkouts ADD COLUMN owner_profile TEXT NOT NULL DEFAULT '';

UPDATE saved_checkouts SET owner_profile = (
    SELECT MIN(s.profile_id) FROM sessions s
    WHERE (s.host = '' OR s.host IN (SELECT id FROM machines WHERE transport = 'self')) AND s.profile_id <> ''
      AND (s.directory = saved_checkouts.path OR substr(s.directory, 1, length(saved_checkouts.path) + 1) = saved_checkouts.path || '/')
)
WHERE (
    SELECT COUNT(DISTINCT s.profile_id) FROM sessions s
    WHERE (s.host = '' OR s.host IN (SELECT id FROM machines WHERE transport = 'self')) AND s.profile_id <> ''
      AND (s.directory = saved_checkouts.path OR substr(s.directory, 1, length(saved_checkouts.path) + 1) = saved_checkouts.path || '/')
) = 1;
