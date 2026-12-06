ALTER TABLE held_phone_pushes ADD COLUMN state_since TEXT NOT NULL DEFAULT '';
ALTER TABLE held_phone_pushes DROP COLUMN run;
