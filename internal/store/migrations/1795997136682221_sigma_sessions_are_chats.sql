UPDATE sessions SET resume_session_id = (SELECT p.runtime_id FROM desktop_panes p WHERE p.session_id = sessions.id AND p.kind = 'agent' AND p.runtime_id != '' ORDER BY p.created_at, p.pane_id LIMIT 1)
WHERE agent = 'sigma' AND resume_session_id = '' AND EXISTS (SELECT 1 FROM desktop_panes p WHERE p.session_id = sessions.id AND p.kind = 'agent' AND p.runtime_id != '');
UPDATE sessions SET lifetime = 'server' WHERE agent = 'sigma';
UPDATE session_runtime SET pending_conversations = '' WHERE session_id IN (SELECT id FROM sessions WHERE agent = 'sigma');
DELETE FROM terminal_views WHERE terminal_id IN (SELECT b.terminal_id FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id WHERE s.agent = 'sigma');
UPDATE desktop_panes SET kind = 'chat', runtime_id = '' WHERE kind = 'agent' AND session_id IN (SELECT id FROM sessions WHERE agent = 'sigma');
DELETE FROM terminal_bindings WHERE session_id IN (SELECT id FROM sessions WHERE agent = 'sigma');
