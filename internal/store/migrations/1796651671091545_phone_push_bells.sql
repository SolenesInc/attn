ALTER TABLE phone_pairings ADD COLUMN push_default TEXT NOT NULL DEFAULT 'all';
ALTER TABLE phone_pairings ADD COLUMN push_paused INTEGER NOT NULL DEFAULT 0;
ALTER TABLE phone_pairings ADD COLUMN push_paused_until TEXT NOT NULL DEFAULT '';

CREATE TABLE phone_push_bells (
    profile_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    level TEXT NOT NULL,
    until TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (profile_id, device_id, session_id)
);

CREATE INDEX idx_phone_push_bells_session ON phone_push_bells(profile_id, session_id);
