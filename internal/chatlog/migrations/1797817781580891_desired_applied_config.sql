ALTER TABLE chat ADD COLUMN desired TEXT NOT NULL DEFAULT '';
ALTER TABLE chat ADD COLUMN desired_gen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat ADD COLUMN applied TEXT NOT NULL DEFAULT '';
ALTER TABLE harness_session ADD COLUMN applied TEXT NOT NULL DEFAULT '';

UPDATE chat
SET desired = CASE
	WHEN leaving_for != '' THEN json_object(
		'harness', COALESCE(json_extract(leaving_for, '$.harness'), ''),
		'model', COALESCE(json_extract(leaving_for, '$.model'), ''),
		'effort', COALESCE(json_extract(leaving_for, '$.effort'), ''),
		'instructions_version', COALESCE((
			SELECT CAST(json_extract(e.data, '$.instructions') AS INTEGER)
			FROM entry e
			WHERE e.chat = chat.id AND e.kind = 'notice' AND json_extract(e.data, '$.instructions') IS NOT NULL
			ORDER BY e.seq DESC LIMIT 1
		), 0)
	)
	WHEN EXISTS (
		SELECT 1 FROM entry e
		WHERE e.chat = chat.id AND e.kind = 'notice' AND json_extract(e.data, '$.model') IS NOT NULL
			AND (chat.harness = '' OR json_extract(e.data, '$.model.harness') = chat.harness)
	) THEN (
		SELECT json_object(
			'harness', COALESCE(json_extract(e.data, '$.model.harness'), chat.harness),
			'model', COALESCE(json_extract(e.data, '$.model.id'), ''),
			'effort', COALESCE(json_extract(e.data, '$.model.effort'), ''),
			'instructions_version', COALESCE((
				SELECT CAST(json_extract(i.data, '$.instructions') AS INTEGER)
				FROM entry i
				WHERE i.chat = chat.id AND i.kind = 'notice' AND json_extract(i.data, '$.instructions') IS NOT NULL
				ORDER BY i.seq DESC LIMIT 1
			), 0)
		)
		FROM entry e
		WHERE e.chat = chat.id AND e.kind = 'notice' AND json_extract(e.data, '$.model') IS NOT NULL
			AND (chat.harness = '' OR json_extract(e.data, '$.model.harness') = chat.harness)
		ORDER BY e.seq DESC LIMIT 1
	)
	WHEN harness != '' THEN json_object(
		'harness', harness,
		'instructions_version', COALESCE((
			SELECT CAST(json_extract(i.data, '$.instructions') AS INTEGER)
			FROM entry i
			WHERE i.chat = chat.id AND i.kind = 'notice' AND json_extract(i.data, '$.instructions') IS NOT NULL
			ORDER BY i.seq DESC LIMIT 1
		), 0)
	)
	ELSE ''
END;

UPDATE chat
SET desired_gen = 1
WHERE desired != '';

UPDATE chat
SET applied = json_object(
	'agent', CASE WHEN instr(journal_host, '/') > 0 THEN substr(journal_host, instr(journal_host, '/') + 1) ELSE '' END,
	'harness', harness,
	'model', COALESCE((
		SELECT json_extract(e.data, '$.model.id')
		FROM entry e
		WHERE e.chat = chat.id AND e.kind = 'notice'
			AND json_extract(e.data, '$.model.harness') = chat.harness
			AND COALESCE(json_extract(e.data, '$.model.asked'), 0) = 0
		ORDER BY e.seq DESC LIMIT 1
	), ''),
	'effort', COALESCE((
		SELECT json_extract(e.data, '$.model.effort')
		FROM entry e
		WHERE e.chat = chat.id AND e.kind = 'notice'
			AND json_extract(e.data, '$.model.harness') = chat.harness
			AND COALESCE(json_extract(e.data, '$.model.asked'), 0) = 0
		ORDER BY e.seq DESC LIMIT 1
	), ''),
	'instructions_version', COALESCE((
		SELECT CAST(json_extract(i.data, '$.instructions') AS INTEGER)
		FROM entry i
		WHERE i.chat = chat.id AND i.kind = 'notice' AND json_extract(i.data, '$.instructions') IS NOT NULL
		ORDER BY i.seq DESC LIMIT 1
	), 0),
	'instructed', CASE WHEN EXISTS (
		SELECT 1 FROM entry e
		WHERE e.chat = chat.id
			AND e.seq > COALESCE((
				SELECT MAX(r.seq) FROM entry r
				WHERE r.chat = chat.id AND r.kind = 'notice'
					AND json_extract(r.data, '$.event') IN ('compacted', 'reset')
			), 0)
			AND (e.kind = 'user' OR (e.kind = 'notice' AND json_extract(e.data, '$.instructions') IS NOT NULL))
	) THEN json('true') ELSE json('false') END,
	'desired_gen', CASE WHEN leaving_for = '' AND COALESCE((
		SELECT json_extract(e.data, '$.model.asked')
		FROM entry e
		WHERE e.chat = chat.id AND e.kind = 'notice' AND json_extract(e.data, '$.model') IS NOT NULL
		ORDER BY e.seq DESC LIMIT 1
	), 0) = 0 THEN desired_gen ELSE 0 END
)
WHERE harness != '';
