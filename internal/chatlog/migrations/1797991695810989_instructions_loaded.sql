UPDATE chat
SET applied = json_set(applied, '$.instructions_loaded', json_extract(applied, '$.instructions_version'))
WHERE applied != '' AND json_extract(applied, '$.instructions_in_session') AND json_extract(applied, '$.instructions_version') IS NOT NULL;
