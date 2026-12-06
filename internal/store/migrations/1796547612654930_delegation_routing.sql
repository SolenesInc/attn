CREATE TABLE session_routings ( session_id TEXT PRIMARY KEY, routing TEXT NOT NULL );
CREATE TRIGGER session_routings_follow_session AFTER DELETE ON sessions BEGIN DELETE FROM session_routings WHERE session_id = OLD.id; END;
ALTER TABLE machines ADD COLUMN groups TEXT NOT NULL DEFAULT '[]';
