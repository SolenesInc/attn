UPDATE entry SET data = json_remove(
    json_set(data, '$.failure', json_patch('{}', json_object(
      'kind', CASE
        WHEN json_extract(data, '$.reason') IN ('signed_out', 'rate_limited', 'key_refused', 'no_credit') THEN json_extract(data, '$.reason')
        WHEN json_extract(data, '$.reason') = 'not_offered' THEN 'model_not_offered'
        WHEN json_extract(data, '$.not_started') THEN 'not_started'
        WHEN json_extract(data, '$.outcome') = 'cut_short' THEN 'agent_exited'
        ELSE 'unknown'
      END,
      'details', json_extract(data, '$.message'),
      'limit', json_extract(data, '$.rate_limit.name'),
      'resets_at', json_extract(data, '$.rate_limit.resets_at')))),
    '$.reason', '$.message', '$.rate_limit')
  WHERE kind = 'end' AND json_extract(data, '$.outcome') IN ('failed', 'cut_short');
