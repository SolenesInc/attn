DROP TRIGGER session_drivers_follow_session;
DROP TRIGGER session_links_follow_session;
DROP INDEX idx_session_links_main;
DROP INDEX idx_session_links_profile_main;
DROP TABLE session_drivers;
DROP TABLE session_links;
ALTER TABLE sessions ADD COLUMN started_by TEXT NOT NULL DEFAULT '';
