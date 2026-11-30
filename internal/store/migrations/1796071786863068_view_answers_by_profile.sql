ALTER TABLE view_drafts ADD COLUMN profile_id TEXT NOT NULL DEFAULT '';
UPDATE view_drafts
SET profile_id = COALESCE(
  (SELECT v.profile_id FROM views v WHERE v.folder != '' AND v.folder || '/view.md' = view_drafts.path LIMIT 1),
  (SELECT a.profile_id FROM attachments a WHERE a.owner_kind = 'view' AND a.owner_id = view_drafts.host || ':' || view_drafts.path LIMIT 1),
  (SELECT id FROM profiles WHERE deleted_at = '' ORDER BY last_used_at DESC, created_at ASC LIMIT 1),
  ''
);
CREATE TABLE view_drafts_by_profile (
  host TEXT NOT NULL,
  path TEXT NOT NULL,
  row TEXT NOT NULL,
  part TEXT NOT NULL,
  answer_json TEXT NOT NULL,
  profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
  PRIMARY KEY (profile_id, host, path, row, part)
);
INSERT INTO view_drafts_by_profile SELECT * FROM view_drafts WHERE profile_id != '';
DROP TABLE view_drafts;
ALTER TABLE view_drafts_by_profile RENAME TO view_drafts;

ALTER TABLE view_sends ADD COLUMN profile_id TEXT NOT NULL DEFAULT '';
UPDATE view_sends
SET profile_id = COALESCE(
  (SELECT v.profile_id FROM views v WHERE v.folder != '' AND v.folder || '/view.md' = view_sends.path LIMIT 1),
  (SELECT d.profile_id FROM view_drafts d WHERE d.host = view_sends.host AND d.path = view_sends.path LIMIT 1),
  (SELECT a.profile_id FROM attachments a WHERE a.owner_kind = 'view' AND a.owner_id = view_sends.host || ':' || view_sends.path LIMIT 1),
  (SELECT id FROM profiles WHERE deleted_at = '' ORDER BY last_used_at DESC, created_at ASC LIMIT 1),
  ''
);
CREATE TABLE view_sends_by_profile (
  host TEXT NOT NULL,
  path TEXT NOT NULL,
  sent_at TEXT NOT NULL,
  responses TEXT NOT NULL,
  told INTEGER NOT NULL,
  profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
  PRIMARY KEY (profile_id, host, path)
);
INSERT INTO view_sends_by_profile SELECT * FROM view_sends WHERE profile_id != '';
DROP TABLE view_sends;
ALTER TABLE view_sends_by_profile RENAME TO view_sends;

UPDATE attachments
SET owner_id = profile_id || ':' || owner_id
WHERE owner_kind = 'view';
