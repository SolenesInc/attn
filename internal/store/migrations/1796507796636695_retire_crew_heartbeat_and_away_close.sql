DELETE FROM settings WHERE key IN ('crew.heartbeat_enabled', 'crew.away_close_enabled', 'crew.away_seconds', 'crew.heartbeat_lead_seconds', 'crew.cache_ttl_seconds') OR key LIKE 'crew.cache_ttl_seconds.%';
DELETE FROM jobs WHERE kind = 'crew_lifecycle_tick';
