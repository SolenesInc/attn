CREATE TABLE session_files (
  session_id TEXT NOT NULL,
  path TEXT NOT NULL,
  how TEXT NOT NULL,
  at TEXT NOT NULL,
  PRIMARY KEY (session_id, path)
);
INSERT INTO session_files (session_id, path, how, at)
SELECT s.id, f.path, 'edited', f.last_at
FROM file_activity f JOIN sessions s ON s.id = f.session_id AND s.host = f.host AND s.profile_id = f.profile_id
WHERE f.source = 'edited';
