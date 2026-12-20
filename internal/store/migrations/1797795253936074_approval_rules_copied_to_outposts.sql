ALTER TABLE approval_rules ADD COLUMN copied_from TEXT NOT NULL DEFAULT '';
CREATE TRIGGER outpost_copy_approval_rule_insert AFTER INSERT ON approval_rules WHEN NEW.copied_from = ''
BEGIN
  DELETE FROM outpost_outbox WHERE tbl = 'approval_rules' AND key = NEW.id;
  INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'approval_rules', NEW.id FROM machines WHERE transport != 'self';
END;
CREATE TRIGGER outpost_copy_approval_rule_delete AFTER DELETE ON approval_rules WHEN OLD.copied_from = ''
BEGIN
  DELETE FROM outpost_outbox WHERE tbl = 'approval_rules' AND key = OLD.id;
  INSERT INTO outpost_outbox(host, tbl, key) SELECT id, 'approval_rules', OLD.id FROM machines WHERE transport != 'self';
END;
