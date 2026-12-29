DELETE FROM settings WHERE key = 'delegation_routing_enabled';
CREATE TEMP TABLE known_routings AS
  SELECT 'here' AS name UNION SELECT 'auto' UNION SELECT 'home'
  UNION SELECT LOWER(id) FROM machines
  UNION SELECT LOWER(name) FROM machines
  UNION SELECT LOWER(json_each.value) FROM machines, json_each(machines.groups) WHERE json_each.value IS NOT NULL;
DELETE FROM settings WHERE key = 'delegation.routing' AND LOWER(TRIM(value)) NOT IN (SELECT name FROM known_routings);
DELETE FROM session_routings WHERE LOWER(TRIM(routing)) NOT IN (SELECT name FROM known_routings);
DROP TABLE known_routings;
