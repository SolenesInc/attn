CREATE TABLE drafts (
  profile_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  id TEXT NOT NULL,
  generation INTEGER NOT NULL,
  content TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (kind, id)
);

CREATE INDEX drafts_by_profile ON drafts (profile_id);

CREATE TRIGGER chat_drafts_end_with_their_chat AFTER UPDATE OF closed_at ON sessions WHEN NEW.closed_at != ''
BEGIN
  DELETE FROM drafts WHERE kind = 'chat' AND id = NEW.id;
END;

CREATE TRIGGER chat_drafts_die_with_their_chat AFTER DELETE ON sessions
BEGIN
  DELETE FROM drafts WHERE kind = 'chat' AND id = OLD.id;
END;
